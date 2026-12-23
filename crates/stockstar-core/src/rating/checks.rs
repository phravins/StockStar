use std::collections::BTreeSet;

use jiff::{ToSpan, civil::Date};
use rust_decimal::{Decimal, RoundingStrategy};

use super::{
    facts::{Facts, Found, fits},
    measure::percent,
};
use crate::{Currency, IsinOrigin, Metric, Period, PeriodLength, StoredFigure};

/// Results are due this long after a quarter, and after a financial year
/// (SEBI listing rules, regulation 33).
const QUARTER_DUE_DAYS: i32 = 45;
const YEAR_DUE_DAYS: i32 = 60;
/// An older last price no longer says what the company costs.
const OLDEST_PRICE_DAYS: i32 = 30;

/// What the data was checked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub kind: CheckKind,
    pub state: CheckState,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    Identity,
    Basis,
    BalanceSheet,
    Periods,
    Revisions,
    Shares,
    Splits,
    Freshness,
}

impl CheckKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Identity => "Identity",
            Self::Basis => "Basis",
            Self::BalanceSheet => "Balance sheet",
            Self::Periods => "Four quarters",
            Self::Revisions => "Revisions",
            Self::Shares => "Number of shares",
            Self::Splits => "Splits and bonuses",
            Self::Freshness => "Freshness",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Passed,
    /// Something to know, which does not stop the rating.
    Flagged,
    /// The data must not be rated.
    Failed,
    /// Nothing to check yet.
    NotChecked,
}
use CheckState::{Failed, Flagged, NotChecked, Passed};

impl CheckState {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Flagged => "flagged",
            Self::Failed => "FAILED",
            Self::NotChecked => "not checked",
        }
    }
}

type Outcome = (CheckState, String);

pub(super) fn run(facts: &Facts, used: &[&StoredFigure]) -> Vec<Check> {
    let results = [
        (CheckKind::Identity, identity(used)),
        (CheckKind::Basis, basis(facts, used)),
        (CheckKind::BalanceSheet, balance_sheet(facts)),
        (CheckKind::Periods, periods(facts)),
        (CheckKind::Revisions, revisions(used)),
        (CheckKind::Shares, shares(facts)),
        (CheckKind::Splits, splits(facts)),
        (CheckKind::Freshness, freshness(facts)),
    ];
    let check = |(kind, (state, detail))| Check {
        kind,
        state,
        detail,
    };
    results.into_iter().map(check).collect()
}

fn listed<T: ToString>(values: impl IntoIterator<Item = T>) -> String {
    let unique: BTreeSet<_> = values.into_iter().map(|v| v.to_string()).collect();
    unique.into_iter().collect::<Vec<_>>().join(", ")
}

/// Prices are stored by ISIN, so the filing has to belong to that ISIN.
fn identity(used: &[&StoredFigure]) -> Outcome {
    if used.is_empty() {
        return (NotChecked, "no figures are used".into());
    }
    let typed = used.iter().filter(|f| f.isin_origin == IsinOrigin::User);
    let typed = listed(typed.map(|f| &f.file_name));
    if !typed.is_empty() {
        return (Flagged, format!("the ISIN was entered by you for {typed}"));
    }
    let any = |origin| used.iter().any(|f| f.isin_origin == origin);
    let detail = if any(IsinOrigin::Listing) {
        "the ISIN of the prices was looked up by the symbol in the filings"
    } else if any(IsinOrigin::Former) {
        "the share has a new ISIN since some of the filings, as after a split"
    } else {
        "every filing states the ISIN of the prices"
    };
    (Passed, detail.into())
}

/// The store gives the figures of one basis at a time, so this also makes sure
/// that nothing else differs between them.
fn basis(facts: &Facts, used: &[&StoredFigure]) -> Outcome {
    let basis = facts.evidence.basis;
    if used.is_empty() {
        return (NotChecked, "no figures are used".into());
    }
    let other = used.iter().map(|f| f.figure.currency);
    let other = listed(other.filter(|c| *c != Currency::INR));
    if !other.is_empty() {
        return (
            Failed,
            format!("amounts are in {other}, but prices are in INR"),
        );
    }
    let standards: Vec<_> = used.iter().map(|f| f.standard).collect();
    if standards.iter().any(|s| *s != standards[0]) {
        let standards = listed(standards);
        return (
            Flagged,
            format!("the years follow different accounting standards: {standards}"),
        );
    }
    (
        Passed,
        format!("all figures are {basis}, {}, INR", standards[0]),
    )
}

/// Assets have to equal equity plus liabilities on the balance sheet that is
/// rated.
fn balance_sheet(facts: &Facts) -> Outcome {
    let Ok(year) = facts.latest_year() else {
        return (NotChecked, "there is no year to rate".into());
    };
    let day = Period::Instant(year.end());
    let result = || -> Found<Outcome> {
        let value = |metric| facts.figure(metric, day).map(|f| f.figure.value);
        let assets = value(Metric::TotalAssets)?;
        let equity = value(Metric::TotalEquity);
        let sides = match (equity, value(Metric::TotalLiabilities)) {
            (Ok(equity), Ok(liabilities)) => vec![equity, liabilities],
            _ => vec![value(Metric::EquityAndLiabilities)?],
        };
        Ok(match difference(assets, &sides)? {
            None => (Passed, format!("{}: both sides are equal", day.title())),
            Some(gap) => (
                Failed,
                format!(
                    "{}: equity and liabilities are {gap} the assets",
                    day.title()
                ),
            ),
        })
    };
    result().unwrap_or_else(|missing| (Failed, format!("cannot be checked. {missing}")))
}

/// Four quarters should add up to the year. Companies may change earlier
/// quarters in the last one, so a gap is flagged and does not stop the rating.
fn periods(facts: &Facts) -> Outcome {
    let mut agreed = 0;
    let mut gaps = Vec::new();
    for &year in &facts.years {
        let Some(quarters) = quarters(year) else {
            continue;
        };
        let year_and_quarters = |find: &dyn Fn(Period) -> Found<Decimal>| {
            let parts: Found<Vec<_>> = quarters.iter().map(|q| find(*q)).collect();
            difference(find(year)?, &parts?)
        };
        let sales = |period| facts.sales(period).map(|f| f.figure.value);
        let profit = |period| facts.profit(period).map(|f| f.figure.value);
        let compared = [
            ("revenue", year_and_quarters(&sales)),
            ("profit", year_and_quarters(&profit)),
        ];
        for (name, result) in compared {
            match result {
                Ok(None) => agreed += 1,
                Ok(Some(gap)) => gaps.push(format!(
                    "{}: the quarters' {name} is {gap} the year's",
                    year.title()
                )),
                // Not all four quarters are stored.
                Err(_) => {}
            }
        }
    }
    match (gaps.is_empty(), agreed) {
        (false, _) => (Flagged, gaps.join("; ")),
        (true, 0) => (NotChecked, "no year has all four quarters stored".into()),
        (true, _) => (Passed, format!("{agreed} yearly totals agree")),
    }
}

fn quarters(year: Period) -> Option<[Period; 4]> {
    let first = year.start()?;
    let quarter = |index: i32| {
        let start = first.checked_add((3 * index).months()).ok()?;
        let next = first.checked_add((3 * index + 3).months()).ok()?;
        Period::duration(start, next.yesterday().ok()?).ok()
    };
    Some([quarter(0)?, quarter(1)?, quarter(2)?, quarter(3)?])
}

fn revisions(used: &[&StoredFigure]) -> Outcome {
    let restated = used.iter().filter(|f| f.version > 1);
    let restated = listed(restated.map(|f| format!("{} (version {})", f.file_name, f.version)));
    if restated.is_empty() {
        return (Passed, "no filing that is used was restated".into());
    }
    (Passed, format!("the latest version is used of {restated}"))
}

/// P/E and P/B stand and fall with the number of shares.
fn shares(facts: &Facts) -> Outcome {
    let Ok(year) = facts.latest_year() else {
        return (NotChecked, "there is no year to rate".into());
    };
    let result = || -> Found<Outcome> {
        // Paid-up capital filed on the wrong scale shows up here.
        let shares = facts.shares_on(year.end())?.value;
        let profit = facts.profit(year)?.figure.value;
        let per_share = facts.figure(Metric::BasicEps, year)?.figure.value;
        let implied = fits(per_share.checked_mul(shares))?;
        let gap = fits(implied.checked_sub(profit))?.abs();
        // The filed amount per share uses the average number over the year, and
        // is rounded to the paisa.
        let allowed = profit.abs() / Decimal::TWO + shares / Decimal::ONE_HUNDRED;
        if gap > allowed {
            return Err(format!(
                "{}: profit divided by the number of shares is far from the filed earnings per share",
                year.title()
            ));
        }
        let counted = facts.share_count_day()?;
        facts.shares_on(counted)?;
        let day = Period::Instant(counted);
        let paid_up = facts.figure(Metric::PaidUpEquity, day)?;
        let filed = paid_up.filed.date;
        if paid_up.isin_origin == IsinOrigin::Former {
            return Err(format!(
                "the share has a new ISIN, as after a split, and the last results with the number \
                 of shares, filed on {filed}, are from before that"
            ));
        }
        if let Some(rescaled) = facts.evidence.rescaled_on.filter(|day| *day > filed) {
            return Err(format!(
                "past prices changed on {rescaled}, as after a bonus, and the last results with the \
                 number of shares were filed on {filed}"
            ));
        }
        if facts.last_bar().is_ok_and(|last| last.day < counted) {
            return Err(format!(
                "the last price is older than the number of shares on {counted}"
            ));
        }
        Ok((
            Passed,
            format!("counted on {counted}, fits the earnings per share"),
        ))
    };
    result().unwrap_or_else(|problem| (Failed, problem))
}

/// Upstox adjusts past prices for splits and bonuses, but not for demergers.
fn splits(facts: &Facts) -> Outcome {
    if facts.evidence.prices.is_empty() {
        return (NotChecked, "no prices are stored".into());
    }
    let Some(jump) = facts.jump else {
        let days = facts.evidence.prices.len();
        return (Passed, format!("no unexplained jump in {days} days"));
    };
    let change = (jump.ratio - Decimal::ONE).saturating_mul(Decimal::ONE_HUNDRED);
    let event = format!(
        "the price moved {}% overnight to {}, as in a demerger or an unadjusted split",
        short(change),
        jump.day
    );
    // Results from before a demerger include the part that was split off.
    let compared = facts.last_two_years().ok().and_then(|(_, y)| y.start());
    match compared {
        Some(start) if jump.day < start => {
            (Flagged, format!("{event}; earlier prices are not used"))
        }
        _ => (
            Failed,
            format!("{event}; results from before and after it cannot be compared"),
        ),
    }
}

fn freshness(facts: &Facts) -> Outcome {
    let today = facts.evidence.today;
    let mut stale = Vec::new();
    if let Some(year) = facts.years.first() {
        let (next, due) = next_results(year.end(), 12, YEAR_DUE_DAYS);
        if due < today {
            return (
                Failed,
                format!("the results of the year to {next} were due by {due} and are not stored"),
            );
        }
        let ends_year = |end: Date| end.month() == year.end().month();
        let (latest, months) = latest_results(facts, *year);
        let (next, _) = next_results(latest, months, 0);
        let days = if ends_year(next) {
            YEAR_DUE_DAYS
        } else {
            QUARTER_DUE_DAYS
        };
        let (_, due) = next_results(latest, months, days);
        if due < today {
            stale.push(format!(
                "the results to {next} were due by {due} and are not stored"
            ));
        }
    }
    if let Ok(last) = facts.last_bar() {
        if last.day.saturating_add(OLDEST_PRICE_DAYS.days()) < today {
            return (Failed, format!("the last price is from {}", last.day));
        }
        let asked = facts.evidence.prices_to.unwrap_or(last.day);
        // Today's price is known once the day is over.
        if today.yesterday().is_ok_and(|yesterday| asked < yesterday) {
            stale.push(format!("prices after {asked} have not been fetched"));
        }
    }
    match (facts.years.first(), stale.is_empty()) {
        (_, false) => (Flagged, format!("STALE: {}", stale.join("; "))),
        (Some(_), true) if !facts.bars.is_empty() => {
            (Passed, "the latest results and prices are stored".into())
        }
        _ => (NotChecked, "results or prices are not stored".into()),
    }
}

/// The end of the latest results, and the months from one report to the next.
/// Small companies may report every half year, and then state no quarters.
fn latest_results(facts: &Facts, year: Period) -> (Date, i32) {
    let periods = facts.evidence.figures.iter().map(|f| f.figure.period);
    let results: Vec<Period> = periods.filter(|p| p.start().is_some()).collect();
    let any = |length| results.iter().any(|p| p.length() == Some(length));
    let half_yearly = any(PeriodLength::HalfYear) && !any(PeriodLength::Quarter);
    let latest = results.iter().map(Period::end).max();
    (
        latest.unwrap_or(year.end()),
        if half_yearly { 6 } else { 3 },
    )
}

/// The end of the next reporting period, and the day its results are due.
fn next_results(end: Date, months: i32, due_days: i32) -> (Date, Date) {
    let start = end.tomorrow().unwrap_or(end);
    let after = start.saturating_add(months.months());
    let next = after.yesterday().unwrap_or(after);
    (next, next.saturating_add(due_days.days()))
}

/// Compares a total with its parts. Every amount may be rounded by half a unit,
/// so gives the difference in words only when it is larger than that.
fn difference(total: Decimal, parts: &[Decimal]) -> Found<Option<String>> {
    let sum = parts
        .iter()
        .try_fold(Decimal::ZERO, |sum, part| sum.checked_add(*part));
    let gap = fits(fits(sum)?.checked_sub(total))?;
    let amounts = || parts.iter().chain([&total]);
    let allowed = rounding_unit(amounts()) * Decimal::from(amounts().count()) / Decimal::TWO;
    if gap.abs() <= allowed {
        return Ok(None);
    }
    let direction = if gap > Decimal::ZERO {
        "above"
    } else {
        "below"
    };
    Ok(Some(match percent(gap.abs(), total.abs()) {
        Some(share) if share >= Decimal::new(1, 2) => format!("{}% {direction}", short(share)),
        _ => format!("slightly {direction}"),
    }))
}

/// The unit that a company rounded its amounts to, as far as they show it. It
/// is one rupee when they show none, and never more than a crore.
fn rounding_unit<'a>(amounts: impl Iterator<Item = &'a Decimal> + Clone) -> Decimal {
    let divides = |unit: &Decimal| {
        amounts
            .clone()
            .all(|a| a.checked_rem(*unit).is_some_and(|rest| rest.is_zero()))
    };
    let units = (0..=7).rev().map(|zeros| Decimal::from(10_i64.pow(zeros)));
    units.into_iter().find(divides).unwrap_or(Decimal::ONE)
}

fn short(value: Decimal) -> Decimal {
    value
        .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
        .normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimals(raw: &[&str]) -> Vec<Decimal> {
        raw.iter().map(|value| value.parse().unwrap()).collect()
    }

    #[test]
    fn rounding_is_allowed_and_no_more() {
        let compare = |total: &str, parts: &[&str]| {
            difference(total.parse().unwrap(), &decimals(parts)).unwrap()
        };
        // In crore: 60 = 25 + 34 is one unit off, 60 = 25 + 33 is two.
        assert_eq!(compare("600000000", &["250000000", "340000000"]), None);
        let gap = compare("600000000", &["250000000", "330000000"]);
        assert_eq!(gap.unwrap(), "3.33% below");
        // Amounts in full rupees must be exact to a rupee or so.
        assert_eq!(compare("600000001", &["250000000", "350000000"]), None);
        let gap = compare("600000007", &["250000000", "350000000"]);
        assert_eq!(gap.unwrap(), "slightly below");
        assert!(difference(Decimal::MAX, &[Decimal::MIN]).is_err());
    }

    #[test]
    fn a_year_has_four_quarters() {
        let year = "2023-04-01..2024-03-31".parse().unwrap();
        let ends = quarters(year).unwrap().map(|q| q.to_string());
        assert_eq!(
            ends,
            [
                "2023-04-01..2023-06-30",
                "2023-07-01..2023-09-30",
                "2023-10-01..2023-12-31",
                "2024-01-01..2024-03-31",
            ]
        );
    }

    #[test]
    fn results_are_due_after_the_next_period() {
        let (next, due) = next_results("2026-06-30".parse().unwrap(), 3, QUARTER_DUE_DAYS);
        assert_eq!(
            (next.to_string(), due.to_string()),
            ("2026-09-30".into(), "2026-11-14".into())
        );
        let (next, due) = next_results("2025-03-31".parse().unwrap(), 12, YEAR_DUE_DAYS);
        assert_eq!(
            (next.to_string(), due.to_string()),
            ("2026-03-31".into(), "2026-05-30".into())
        );
    }
}
