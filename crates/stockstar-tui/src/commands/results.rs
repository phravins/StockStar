//! Gets the results of companies in the United States, and says which ones of
//! companies in India a rating still needs and where to get them.

use std::{
    io::Write,
    process::{Command, Stdio},
};

use anyhow::Result;
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date};
use stockstar_core::{Basis, Listing, Market, PeriodLength, SourceKind, to_india_time};
use stockstar_sources::{
    ecb::Ecb,
    fincrux::{Fincrux, FincruxError},
    sec::{Filed, Sec, SecError},
};
use stockstar_store::{Store, StoredFiling};

use super::{prices::Sources, rate::foreign_currency, shares::resolve, show::NOT_OFFICIAL};
use crate::Outcome;

/// Three years in a row are the least that is rated.
const YEARS: usize = 3;
/// Results are due this many days after the end of a year or a quarter.
const YEAR_DUE_DAYS: i32 = 60;
const QUARTER_DUE_DAYS: i32 = 45;
/// From this quarter on, NSE lists results as integrated filings on a page of
/// their own.
const FIRST_INTEGRATED: Date = Date::constant(2025, 3, 31);
/// The first companies publish their results so many days after a quarter.
const FIRST_RESULTS_DAYS: i32 = 15;
/// The data service for India takes few requests, so it is asked again after
/// this time while new results are due, and after that one when it had none.
const WHILE_DUE: SignedDuration = SignedDuration::from_hours(7 * 24);
const WHEN_NONE: SignedDuration = SignedDuration::from_hours(14 * 24);
/// The SEC has no such limit, and results can be filed on any day.
const AT_THE_SEC: SignedDuration = SignedDuration::from_hours(20);

/// Whether results of companies in India are taken from the data service. They
/// stay off until those of five companies, as the service gives them, agree with
/// the reports of the companies: `zz_probe india` prints them.
pub const USES_FINCRUX: bool = false;

/// Fetches the results of these companies from everywhere, and the exchange
/// rates that go with them.
pub async fn fetch(
    store: &mut Store,
    sources: &Sources,
    shares: &[Listing],
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let mut found = vec![from_sec(store, &sources.sec, shares, now, out).await?];
    if let Some(fincrux) = &sources.fincrux {
        found.push(from_fincrux(store, fincrux, shares, now, out).await?);
    }
    if need_rates(store, shares)? {
        found.push(fetch_rates(store, &sources.ecb, out).await?);
    }
    let is_good = found.iter().all(|outcome| *outcome == Outcome::Good);
    Ok(if is_good {
        Outcome::Good
    } else {
        Outcome::Problems
    })
}

/// How a company in India gets its results from the data service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FromService {
    /// The service knows only shares on NSE.
    NotCovered,
    /// The files of the company are all there, and they count more.
    NotNeeded,
    /// It is time to ask.
    Due,
    /// Nothing new can be there yet.
    UpToDate,
    /// It had nothing about this company, and is asked again on that day.
    HasNone(Date),
    /// The free requests are used up until then.
    UsedUp(Timestamp),
}

/// Whether the data service is to be asked about a company now.
pub fn from_service(store: &Store, share: &Listing, now: Timestamp) -> Result<FromService> {
    if share.id.market() != Market::India || !share.venue.on_nse() {
        return Ok(FromService::NotCovered);
    }
    let filings = store.filings(&share.id)?;
    if quarters(&filings, now)
        .iter()
        .all(|(_, stored)| stored.is_some())
    {
        return Ok(FromService::NotNeeded);
    }
    let asked_at = store.asked_at(&share.id)?;
    let due = || -> Result<FromService> {
        Ok(match store.paused_until(SourceKind::Fincrux, now)? {
            Some(until) => FromService::UsedUp(until),
            None => FromService::Due,
        })
    };
    let Some(asked_at) = asked_at else {
        return due();
    };
    let Some(stored) = store.collected(&share.id)? else {
        let again = asked_at + WHEN_NONE;
        if again > now {
            return Ok(FromService::HasNone(to_india_time(again).date()));
        }
        return due();
    };
    // After a split the number of shares has to be counted again.
    let history = store.price_history(&share.id)?;
    let rescaled = history.and_then(|history| history.rescaled_on);
    let has_new_scale = rescaled.is_some_and(|day| day > to_india_time(asked_at).date());
    let periods = stored.figures.iter().map(|stored| stored.figure.period);
    let latest = periods
        .filter(|p| p.length().is_some())
        .map(|p| p.end())
        .max();
    let next = latest.map(|end| end.saturating_add(1.day()).saturating_add(3.months()));
    let is_time = next.is_none_or(|next| {
        next.saturating_add(FIRST_RESULTS_DAYS.days()) <= to_india_time(now).date()
    });
    if has_new_scale || (is_time && asked_at + WHILE_DUE <= now) {
        due()
    } else {
        Ok(FromService::UpToDate)
    }
}

/// Whether the source of a company's results can have something new. The one
/// for India needs a key of the user.
pub fn is_due(store: &Store, share: &Listing, with_key: bool, now: Timestamp) -> Result<bool> {
    match share.id.market() {
        Market::India => Ok(with_key && from_service(store, share, now)? == FromService::Due),
        Market::UnitedStates => {
            let asked_at = store.asked_at(&share.id)?;
            Ok(asked_at.is_none_or(|at| at + AT_THE_SEC <= now))
        }
    }
}

/// Asks the data service for the results of the companies in India that need
/// them. It takes only a few requests a day, so the others are left out.
pub async fn from_fincrux(
    store: &mut Store,
    fincrux: &Fincrux,
    shares: &[Listing],
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let mut outcome = Outcome::Good;
    for share in shares {
        match from_service(store, share, now)? {
            FromService::Due => {}
            FromService::UsedUp(until) => {
                writeln!(out, "{}: {}", share.symbol, used_up(until))?;
                break;
            }
            _ => continue,
        }
        let error = match ask(store, fincrux, share, now, out).await? {
            Ok(()) => continue,
            Err(error) => error,
        };
        writeln!(out, "{}: no results: {error}", share.symbol)?;
        out.flush()?;
        match error {
            FincruxError::NoResults => {}
            FincruxError::UsedUp { .. } => break,
            // It would refuse the next question too.
            FincruxError::BadKey | FincruxError::Refused(_) => return Ok(Outcome::Problems),
            _ => outcome = Outcome::Problems,
        }
    }
    Ok(outcome)
}

/// Says when the data service takes requests again.
pub fn used_up(until: Timestamp) -> String {
    let until = to_india_time(until).strftime("%d %b, %H:%M in India");
    format!("the free requests of today at Fincrux are used up; it goes on after {until}")
}

/// Asks about one company, and stores the results or why there are none.
pub async fn ask(
    store: &mut Store,
    fincrux: &Fincrux,
    share: &Listing,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Result<(), FincruxError>> {
    let known = store.collected(&share.id)?.map(|stored| stored.basis);
    let order = match known {
        Some(Basis::Standalone) => [Basis::Standalone, Basis::Consolidated],
        _ => [Basis::Consolidated, Basis::Standalone],
    };
    let mut answer = Err(FincruxError::NoResults);
    for basis in order {
        answer = fincrux.results(share, basis).await;
        if !matches!(answer, Err(FincruxError::NoResults)) {
            break;
        }
    }
    let results = match answer {
        Ok(results) => results,
        Err(error) => {
            match &error {
                FincruxError::UsedUp { wait } => {
                    let wait = SignedDuration::try_from(*wait).unwrap_or(SignedDuration::ZERO);
                    store.pause(SourceKind::Fincrux, now + wait)?;
                }
                // The same question would get the same answer tomorrow.
                FincruxError::NoResults
                | FincruxError::OtherShare(_)
                | FincruxError::BadResponse(_) => store.note_question(&share.id, now)?,
                FincruxError::BadKey
                | FincruxError::Refused(_)
                | FincruxError::Unavailable(_)
                | FincruxError::Network(_) => {}
            }
            return Ok(Err(error));
        }
    };
    store.add_companies(std::slice::from_ref(share))?;
    store.save_collected(&results)?;
    store.note_question(&share.id, now)?;
    let periods = results.figures.iter().map(|figure| figure.period);
    let years = periods
        .clone()
        .filter(|p| p.length() == Some(PeriodLength::Year));
    let years: std::collections::BTreeSet<Date> = years.map(|p| p.end()).collect();
    let latest = periods
        .filter(|p| p.length().is_some())
        .map(|p| p.end())
        .max();
    let latest = latest.map_or(String::new(), |end| format!(", the latest to {end}"));
    writeln!(
        out,
        "{}: {} results of {} years from Fincrux{latest}; {NOT_OFFICIAL}",
        share.symbol,
        results.basis,
        years.len()
    )?;
    if let Some(first) = results.held.first() {
        let count = match results.held.len() {
            1 => "1 figure".to_owned(),
            count => format!("{count} figures"),
        };
        writeln!(
            out,
            "  {count} held back, from {}: {}",
            first.metric.label(),
            first.reason
        )?;
    }
    out.flush()?;
    Ok(Ok(()))
}

/// Fetches all results that the companies of these shares filed with the SEC.
/// Shares in India are left out. A company without any results is no problem.
pub async fn from_sec(
    store: &mut Store,
    sec: &Sec,
    shares: &[Listing],
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let mut outcome = Outcome::Good;
    let there = |share: &&Listing| share.id.market() == Market::UnitedStates;
    for share in shares.iter().filter(there) {
        write!(out, "{}: ", share.symbol)?;
        match sec.filings(share).await {
            Ok(Filed { filings, newer }) => {
                let new = store.replace_filings(&filings, newer.as_ref())?;
                store.note_question(&share.id, now)?;
                let latest = filings
                    .iter()
                    .max_by_key(|f| (f.period.end(), f.filed.date));
                let latest = latest.map_or(String::new(), |filing| {
                    let end = filing.period.end();
                    format!(", the latest to {end}, filed {}", filing.filed.date)
                });
                writeln!(
                    out,
                    "{} filings from the SEC, {new} new{latest}",
                    filings.len()
                )?;
                if let Some(newer) = newer {
                    writeln!(out, "  {newer}")?;
                }
            }
            Err(error) => {
                writeln!(out, "no results: {error}")?;
                let is_answer = matches!(
                    error,
                    SecError::UnknownCompany | SecError::OtherSymbol { .. } | SecError::NoResults
                );
                if is_answer {
                    store.note_question(&share.id, now)?;
                } else {
                    outcome = Outcome::Problems;
                }
            }
        }
        out.flush()?;
    }
    Ok(outcome)
}

/// Whether any of these companies keeps its books in another currency than the
/// one its shares are traded in.
pub fn need_rates(store: &Store, shares: &[Listing]) -> Result<bool> {
    let there = |share: &&Listing| share.id.market() == Market::UnitedStates;
    for share in shares.iter().filter(there) {
        if foreign_currency(&store.figures(&share.id, Basis::Consolidated, None)?).is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Gets the exchange rates of the last day from the European Central Bank.
pub async fn fetch_rates(store: &mut Store, ecb: &Ecb, out: &mut impl Write) -> Result<Outcome> {
    match ecb.rates().await {
        Ok(fetch) => {
            store.save_rates(&fetch)?;
            let day = fetch.rates.iter().map(|rate| rate.day).max();
            let day = day.map_or(String::new(), |day| format!(" of {day}"));
            writeln!(out, "Exchange rates{day} from the European Central Bank")?;
            Ok(Outcome::Good)
        }
        Err(error) => {
            writeln!(out, "no exchange rates: {error}")?;
            Ok(Outcome::Problems)
        }
    }
}

pub fn needed(
    store: &Store,
    name: &str,
    open: bool,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let share = resolve(store, name)?;
    let filings = store.filings(&share.id)?;
    if share.id.market() == Market::UnitedStates {
        writeln!(
            out,
            "{} ({})\n\n{} filings are stored. The results of companies in the United States come \
             from the SEC by themselves: stockstar fetch {}",
            share.name,
            share.id,
            filings.len(),
            share.id
        )?;
        return Ok(Outcome::Good);
    }
    writeln!(out, "{} ({}, {})\n", share.name, share.symbol, share.id)?;
    let quarters = quarters(&filings, now);
    for (end, stored) in &quarters {
        let quarter = end.strftime("quarter to %-d %B %Y");
        match stored {
            Some(filing) => writeln!(
                out,
                "  stored   {quarter}, {}, filed {}",
                filing.basis, filing.filed.date
            )?,
            None => writeln!(out, "  MISSING  {quarter}")?,
        }
    }
    if let Some(found) = store.collected(&share.id)? {
        writeln!(
            out,
            "\n{} results from {} are stored; a {NOT_OFFICIAL}. The official files below count more.",
            found.basis, found.source
        )?;
    }
    let pages = pages(&share, &quarters);
    if pages.is_empty() {
        writeln!(
            out,
            "\nEverything a rating needs is stored. Run: stockstar rate {}",
            share.symbol
        )?;
        return Ok(Outcome::Good);
    }
    let exchange = if share.venue.on_nse() { "NSE" } else { "BSE" };
    writeln!(
        out,
        "\nThe exact figures are in the files that the company sent to {exchange}:\n  1. Open"
    )?;
    for (what, page) in &pages {
        writeln!(out, "     {page}\n       {what}")?;
    }
    writeln!(
        out,
        "  2. For each quarter above, take the consolidated row, or the standalone one if\n     \
            there is no other, and download its XBRL file (.xml, not iXBRL). Keep the name\n     \
            of the file.\n  \
         3. Run: stockstar import\n     \
            It reads all results files in your Downloads folder."
    )?;
    if open && !open_all(&pages) {
        writeln!(
            out,
            "\nThe browser could not be started; please open the address yourself"
        )?;
    }
    Ok(Outcome::Good)
}

/// The quarters whose results a rating of a company in India needs, each with
/// the stored filing, if there is one.
pub fn quarters(filings: &[StoredFiling], now: Timestamp) -> Vec<(Date, Option<&StoredFiling>)> {
    let ends = period_ends(to_india_time(now).date()).into_iter();
    let stored = |end| filings.iter().find(|filing| filing.period.end() == end);
    ends.map(|end| (end, stored(end))).collect()
}

/// The pages of the exchange with the missing ones of these results, each with
/// what to look for there. There are none when nothing is missing.
pub fn pages(share: &Listing, quarters: &[(Date, Option<&StoredFiling>)]) -> Vec<(String, String)> {
    let missing = quarters.iter().filter(|(_, stored)| stored.is_none());
    let missing: Vec<Date> = missing.map(|(end, _)| *end).collect();
    if share.venue.on_nse() || missing.is_empty() {
        return nse_pages(&share.symbol, &missing);
    }
    let code = share.bse_code.as_deref().unwrap_or(&share.symbol);
    let find = format!("look up {code} and go to its financial results");
    vec![(find, "https://www.bseindia.com".to_owned())]
}

/// Opens the pages in the browser, and tells whether all of them could be.
pub fn open_all(pages: &[(String, String)]) -> bool {
    // Every page has to open, not only the first.
    let failed = pages.iter().filter(|(_, page)| !open_page(page));
    failed.count() == 0
}

/// The last three financial years whose results are due, and the last quarter
/// if it is a later one. The results of a year come with its last quarter.
fn period_ends(today: Date) -> Vec<Date> {
    let is_year = |end: &Date| end.month() == 3;
    let was_due = |end: &Date| {
        let days = if is_year(end) {
            YEAR_DUE_DAYS
        } else {
            QUARTER_DUE_DAYS
        };
        end.saturating_add(days.days()) < today
    };
    // The day before the start of each quarter, going back from this October.
    let start = Date::constant(today.year(), 10, 1);
    let starts = (0..24).map(|index| start.saturating_sub((3 * index).months()));
    let ends = starts.filter_map(|start| start.yesterday().ok());
    let due: Vec<Date> = ends.filter(was_due).collect();
    let years = due.iter().filter(|end| is_year(end)).take(YEARS);
    let quarter = due.first().filter(|end| !is_year(end));
    quarter.into_iter().chain(years).copied().collect()
}

/// The pages of NSE that list the results of these quarters, each with what to
/// look for there.
fn nse_pages(symbol: &str, ends: &[Date]) -> Vec<(String, String)> {
    let mut encoded = String::new();
    for byte in symbol.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    let page =
        |name: &str| format!("https://www.nseindia.com/companies-listing/{name}?symbol={encoded}");
    let mut pages = Vec::new();
    if ends.iter().any(|end| *end >= FIRST_INTEGRATED) {
        pages.push((
            "for March 2025 and later, under \"Integrated Filing - Financials\"".to_owned(),
            page("corporate-integrated-filing"),
        ));
    }
    if ends.iter().any(|end| *end < FIRST_INTEGRATED) {
        pages.push((
            "for the quarters before March 2025".to_owned(),
            page("corporate-filings-financial-results"),
        ));
    }
    pages
}

fn open_page(page: &str) -> bool {
    let (program, before): (_, &[&str]) = if cfg!(target_os = "windows") {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else {
        ("xdg-open", &[])
    };
    let mut command = Command::new(program);
    command.args(before).arg(page);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.status().is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_three_years_and_a_later_quarter() {
        let ends = |today: &str| -> Vec<String> {
            let ends = period_ends(today.parse().unwrap());
            ends.iter().map(Date::to_string).collect()
        };
        let years = ["2026-03-31", "2025-03-31", "2024-03-31"];
        assert_eq!(ends("2026-12-23")[0], "2026-09-30");
        assert_eq!(ends("2026-12-23")[1..], years);
        assert_eq!(ends("2026-07-01"), years);
        // In May the results of the year are not due yet.
        assert_eq!(
            ends("2026-05-20"),
            ["2025-12-31", "2025-03-31", "2024-03-31", "2023-03-31"]
        );
        assert_eq!(ends("2026-01-01")[0], "2025-09-30");
    }

    #[test]
    fn symbols_are_safe_in_an_address() {
        let address = |symbol| nse_pages(symbol, &[FIRST_INTEGRATED]).remove(0).1;
        assert!(address("M&M").ends_with("?symbol=M%26M"));
        assert!(address("BAJAJ-AUTO").ends_with("?symbol=BAJAJ-AUTO"));
    }

    #[test]
    fn names_the_page_of_nse_that_has_the_quarter() {
        let names = |ends: &[&str]| -> Vec<String> {
            let ends: Vec<Date> = ends.iter().map(|end| end.parse().unwrap()).collect();
            let pages = nse_pages("TCS", &ends).into_iter();
            let name = |page: String| page.rsplit('/').next().unwrap().to_owned();
            pages.map(|(_, page)| name(page)).collect()
        };
        let new = "corporate-integrated-filing?symbol=TCS";
        let old = "corporate-filings-financial-results?symbol=TCS";
        assert_eq!(names(&["2026-09-30", "2025-03-31"]), [new]);
        assert_eq!(names(&["2024-12-31", "2024-03-31"]), [old]);
        assert_eq!(names(&["2025-03-31", "2024-03-31"]), [new, old]);
    }
}
