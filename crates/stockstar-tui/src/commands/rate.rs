use std::{collections::BTreeSet, io::Write};

use anyhow::{Result, bail};
use jiff::{Timestamp, ToSpan};
use rust_decimal::{Decimal, RoundingStrategy};
use stockstar_core::{
    Basis, Market,
    rating::{
        Assessment, CheckKind, CheckState, Evidence, Reading, Score, Unit, Verdict, YEARS, assess,
    },
    to_india_time,
};
use stockstar_store::{CompanySummary, Store};

use super::show::{figures_in_force, find, write_heading};
use crate::{
    Outcome,
    format::{amount, price},
};

/// The rules are made for results in India, and the prices of shares in the
/// United States come from a source that nobody vouches for.
pub fn is_rated(company: &CompanySummary) -> bool {
    company.share.market() == Market::India
}

/// Rates a company from what is stored. Gives `None` when it has no figures on
/// the basis.
pub fn rate(
    store: &Store,
    company: &CompanySummary,
    basis: Option<Basis>,
    now: Timestamp,
) -> Result<Option<(Basis, Assessment)>> {
    let Some(kind) = company.entity_kind.filter(|_| is_rated(company)) else {
        return Ok(None);
    };
    let Some((basis, figures)) = figures_in_force(store, company, basis, None)? else {
        return Ok(None);
    };
    let today = to_india_time(now).date();
    let first = today.saturating_sub((YEARS as i64).years());
    let history = store.price_history(&company.share)?;
    let assessment = assess(&Evidence {
        kind,
        basis,
        figures: &figures,
        prices: &store.prices_since(&company.share, first)?,
        prices_to: history.as_ref().map(|h| h.asked_to),
        rescaled_on: history.and_then(|h| h.rescaled_on),
        today,
    });
    Ok(Some((basis, assessment)))
}

/// One line for each company.
pub fn all(
    store: &Store,
    basis: Option<Basis>,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let (companies, elsewhere): (Vec<_>, Vec<_>) =
        store.companies()?.into_iter().partition(is_rated);
    let (companies, without): (Vec<_>, Vec<_>) = companies
        .into_iter()
        .partition(|company| company.filings > 0);
    let elsewhere = match elsewhere.len() {
        0 => String::new(),
        count => format!("{count} in the United States: {NOT_IN_US}"),
    };
    if companies.is_empty() {
        writeln!(
            out,
            "No results are stored yet, so there is nothing to rate. See: stockstar results SYMBOL"
        )?;
        if !elsewhere.is_empty() {
            writeln!(out, "{elsewhere}")?;
        }
        return Ok(Outcome::Good);
    }
    writeln!(
        out,
        "{:<14}{:<11}{:>6}  {:<12}{:<12}Remarks",
        "Symbol", "Rating", "Points", "Year to", "Prices to"
    )?;
    for company in companies {
        let symbol = company.symbol.as_deref().unwrap_or(company.share.as_str());
        let Some((_, assessment)) = rate(store, &company, basis, now)? else {
            writeln!(out, "{symbol:<14}no figures on this basis")?;
            continue;
        };
        let (rating, points, remarks) = match &assessment.verdict {
            Verdict::Rated {
                stars: count,
                points,
                capped,
            } => {
                let cap = capped.then_some("capped after a loss");
                let flags = assessment.checks.iter().filter(|check| {
                    check.kind == CheckKind::Freshness && check.state == CheckState::Flagged
                });
                let remarks = cap.into_iter().chain(flags.map(|f| f.detail.as_str()));
                (
                    stars(*count),
                    two_places(*points),
                    remarks.collect::<Vec<_>>().join("; "),
                )
            }
            Verdict::NotRated { reasons } => {
                let more = match reasons.len() {
                    0 | 1 => String::new(),
                    count => format!(" (and {} more)", count - 1),
                };
                let first = reasons.first().map_or("", String::as_str);
                (
                    "no rating".to_owned(),
                    "-".to_owned(),
                    first.to_owned() + &more,
                )
            }
        };
        let day = |day: Option<jiff::civil::Date>| day.map_or("-".to_owned(), |d| d.to_string());
        writeln!(
            out,
            "{symbol:<14}{rating:<11}{points:>6}  {:<12}{:<12}{remarks}",
            day(assessment.year.map(|year| year.end())),
            day(assessment.price_day),
        )?;
    }
    if !without.is_empty() {
        let count = match without.len() {
            1 => "1 more company has".to_owned(),
            count => format!("{count} more companies have"),
        };
        writeln!(
            out,
            "\n{count} prices but no results and cannot be rated yet"
        )?;
    }
    if !elsewhere.is_empty() {
        writeln!(out, "\n{elsewhere}")?;
    }
    writeln!(out, "\n{NOT_ADVICE}")?;
    Ok(Outcome::Good)
}

const NOT_IN_US: &str = "only companies in India are rated so far";
const NOT_ADVICE: &str = "Stars come from fixed rules and are not investment advice.";

/// The full account of one rating: every measure, check and value behind it.
pub fn one(
    store: &Store,
    company: &str,
    basis: Option<Basis>,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let company = find(store, company)?;
    let Some((used, assessment)) = rate(store, &company, basis, now)? else {
        if !is_rated(&company) {
            bail!(
                "{} is listed in the United States, and {NOT_IN_US}; see its results with \
                 `stockstar show {}`",
                company.name,
                company.share
            );
        }
        if company.filings == 0 {
            let symbol = company.symbol.as_deref().unwrap_or(company.share.as_str());
            bail!(
                "no results are stored for {}; see which ones are needed with `stockstar results {symbol}`",
                company.name
            );
        }
        bail!("no figures are stored for {} on this basis", company.name);
    };
    write_heading(&company, out)?;
    match &assessment.verdict {
        Verdict::Rated {
            stars: count,
            points,
            capped,
        } => {
            writeln!(out, "{}  {} of 5", stars(*count), two_places(*points))?;
            if *capped {
                writeln!(out, "Capped, because the latest year ended with a loss")?;
            }
        }
        Verdict::NotRated { reasons } => {
            writeln!(out, "No rating")?;
            for reason in reasons {
                writeln!(out, "  - {reason}")?;
            }
            let filings = store.filings(&company.share)?;
            if filings.iter().any(|filing| !filing.held.is_empty()) {
                writeln!(out, "Some figures were held back: see `stockstar filings`")?;
            }
            if basis.is_none()
                && used == Basis::Consolidated
                && !store
                    .figures(&company.share, Basis::Standalone, None)?
                    .is_empty()
            {
                writeln!(out, "Standalone figures are stored too: --basis standalone")?;
            }
        }
    }
    write!(out, "{used} figures")?;
    if let Some(year) = assessment.year {
        write!(out, ", {}", year.title())?;
    }
    if let Some(day) = assessment.price_day {
        write!(out, ", prices to {day}")?;
    }
    writeln!(out)?;

    for factor in &assessment.factors {
        let points = factor.points.map_or("-".to_owned(), two_places);
        writeln!(
            out,
            "\n{:<28}{:>12}{points:>8}   weight {}%",
            factor.factor.label(),
            "",
            factor.factor.weight()
        )?;
        for score in &factor.scores {
            let (value, note) = reading(score);
            let label = score.measure.label();
            writeln!(out, "  {label:<26}{value:>12}{:>8}{note}", score.points)?;
        }
    }

    writeln!(out, "\nChecks")?;
    for check in &assessment.checks {
        writeln!(
            out,
            "  {:<13}{:<20}{}",
            check.state.label(),
            check.kind.label(),
            check.detail
        )?;
    }
    write_sources(&assessment, out)?;
    writeln!(out, "\n{NOT_ADVICE}")?;
    Ok(Outcome::Good)
}

fn write_sources(assessment: &Assessment, out: &mut impl Write) -> Result<()> {
    let scores = || assessment.factors.iter().flat_map(|f| &f.scores);
    let mut figures: Vec<_> = scores().flat_map(|score| &score.figures).collect();
    figures.sort_by_key(|f| (f.figure.metric, std::cmp::Reverse(f.figure.period.end())));
    figures.dedup();
    let closes: BTreeSet<_> = scores().flat_map(|score| &score.closes).collect();
    if figures.is_empty() && closes.is_empty() {
        return Ok(());
    }
    writeln!(out, "\nValues used")?;
    for stored in figures {
        let figure = &stored.figure;
        writeln!(
            out,
            "  {:<30}{:<22}{:>22}  filed {} v{}  {}",
            figure.metric.label(),
            figure.period.title(),
            amount(figure),
            stored.filed.date,
            stored.version,
            stored.file_name
        )?;
    }
    for (day, close) in closes {
        let price = format!("INR {}", price(*close, Market::India));
        writeln!(
            out,
            "  {:<30}{:<22}{price:>22}",
            "Closing price",
            day.to_string()
        )?;
    }
    Ok(())
}

/// The value as text, and why it is missing when a fixed rule decided.
fn reading(score: &Score) -> (String, String) {
    match score.reading {
        Reading::Settled { because, .. } => ("-".to_owned(), format!("   {because}")),
        Reading::Value(value) => {
            let text = match score.measure.unit() {
                Unit::Percent => format!("{}%", two_places(value)),
                Unit::Times => format!("{}x", two_places(value)),
                Unit::Years => format!("{value} of {}", score.figures.len()),
            };
            (text, String::new())
        }
    }
}

pub fn two_places(value: Decimal) -> String {
    let rounded = value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    format!("{rounded:.2}")
}

pub fn stars(count: u8) -> String {
    let filled = usize::from(count.min(5));
    "★".repeat(filled) + &"☆".repeat(5 - filled)
}

#[cfg(test)]
pub mod tests;
