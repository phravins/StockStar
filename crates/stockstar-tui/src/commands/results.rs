//! Gets the results of companies in the United States, and says which ones of
//! companies in India a rating still needs and where to get them.

use std::{
    io::Write,
    process::{Command, Stdio},
};

use anyhow::Result;
use jiff::{Timestamp, ToSpan, civil::Date};
use stockstar_core::{Listing, Market, to_india_time};
use stockstar_sources::sec::{Filed, Sec, SecError};
use stockstar_store::Store;

use super::shares::resolve;
use crate::Outcome;

/// Three years in a row are the least that is rated.
const YEARS: usize = 3;
/// Results are due this many days after the end of a year or a quarter.
const YEAR_DUE_DAYS: i32 = 60;
const QUARTER_DUE_DAYS: i32 = 45;

/// Fetches all results that the companies of these shares filed with the SEC.
/// Shares in India are left out. A company without any results is no problem.
pub async fn from_sec(
    store: &mut Store,
    sec: &Sec,
    shares: &[Listing],
    out: &mut impl Write,
) -> Result<Outcome> {
    let mut outcome = Outcome::Good;
    let there = |share: &&Listing| share.id.market() == Market::UnitedStates;
    for share in shares.iter().filter(there) {
        write!(out, "{}: ", share.symbol)?;
        match sec.filings(share).await {
            Ok(Filed { filings, newer }) => {
                let new = store.replace_filings(&filings, newer.as_ref())?;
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
                if !is_answer {
                    outcome = Outcome::Problems;
                }
            }
        }
        out.flush()?;
    }
    Ok(outcome)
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
            share.symbol
        )?;
        return Ok(Outcome::Good);
    }
    let ends = period_ends(to_india_time(now).date());
    writeln!(out, "{} ({}, {})\n", share.name, share.symbol, share.id)?;
    let mut missing = 0;
    for end in &ends {
        let quarter = end.strftime("quarter to %-d %B %Y");
        let mut stored = filings.iter().filter(|filing| filing.period.end() == *end);
        match stored.next() {
            Some(filing) => writeln!(
                out,
                "  stored   {quarter}, {}, filed {}",
                filing.basis, filing.filed.date
            )?,
            None => {
                missing += 1;
                writeln!(out, "  MISSING  {quarter}")?;
            }
        }
    }
    if missing == 0 {
        writeln!(
            out,
            "\nEverything a rating needs is stored. Run: stockstar rate {}",
            share.symbol
        )?;
        return Ok(Outcome::Good);
    }
    let (exchange, page, find) = if share.venue.on_nse() {
        ("NSE", page(&share.symbol), String::new())
    } else {
        let code = share.bse_code.as_deref().unwrap_or(&share.symbol);
        let find = format!(", look up {code}, and go to its financial results");
        ("BSE", "https://www.bseindia.com".to_owned(), find)
    };
    writeln!(
        out,
        "\nThe exact figures are in the files that the company sent to {exchange}:\n  \
         1. Open {page}{find}\n  \
         2. For each quarter above, take the consolidated row, or the standalone one if\n     \
            there is no other, and download its XBRL file. Keep the name of the file.\n  \
         3. Run: stockstar import\n     \
            It reads all results files in your Downloads folder."
    )?;
    if open && !open_page(&page) {
        writeln!(
            out,
            "\nThe browser could not be started; please open the address yourself"
        )?;
    }
    Ok(Outcome::Good)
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

fn page(symbol: &str) -> String {
    let mut encoded = String::new();
    for byte in symbol.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!(
        "https://www.nseindia.com/companies-listing/corporate-filings-financial-results?symbol={encoded}"
    )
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
        assert!(page("M&M").ends_with("?symbol=M%26M"));
        assert!(page("BAJAJ-AUTO").ends_with("?symbol=BAJAJ-AUTO"));
    }
}
