//! Brings daily prices up to date by asking only for the days that are missing.
//!
//! Every request for more days also covers the stored day next to them. If the
//! price of that day has changed, the source has recalculated its history, for
//! example after a share split, and the whole history is fetched again.

use std::{io::Write, sync::Arc};

use anyhow::Result;
use jiff::{Timestamp, ToSpan, civil::Date};
use stockstar_core::{DailyBar, Isin, to_india_time};
use stockstar_sources::upstox::{Upstox, UpstoxError};
use stockstar_store::{CompanySummary, PriceHistory, PriceUpdate, Store};
use thiserror::Error;
use tokio::task::JoinSet;

use crate::Outcome;

/// How far back the first fetch goes when the user does not say.
const DEFAULT_YEARS: i32 = 10;

/// The latest day whose prices can be asked for. Upstox adds a day to its
/// history only after that day is over in India.
pub fn last_complete_day(now: Timestamp) -> Date {
    let today = to_india_time(now).date();
    today.yesterday().unwrap_or(today)
}

/// Days to ask for, and the stored day among them that must not have changed.
#[derive(Debug, Clone, PartialEq)]
struct Gap {
    first: Date,
    last: Date,
    overlap: Option<DailyBar>,
}

/// One company that needs prices.
#[derive(Debug, Clone)]
pub struct Job {
    company: CompanySummary,
    /// The whole range that will be covered afterwards.
    first: Date,
    last: Date,
    gaps: Vec<Gap>,
    /// The first day with a stored price, if there is any.
    oldest: Option<Date>,
}

/// Works out what to ask for. Gives `None` when nothing is missing.
pub fn plan(
    store: &Store,
    company: &CompanySummary,
    from: Option<Date>,
    last: Date,
) -> Result<Option<Job>> {
    let history = store.price_history(&company.isin)?;
    let gaps = missing_days(history.as_ref(), from, last);
    let Some(first_gap) = gaps.first() else {
        return Ok(None);
    };
    let asked_from = history.as_ref().map_or(first_gap.first, |h| h.asked_from);
    Ok(Some(Job {
        company: company.clone(),
        first: from.map_or(asked_from, |from| from.min(asked_from)),
        last,
        gaps,
        oldest: history.and_then(|h| h.first).map(|bar| bar.day),
    }))
}

fn missing_days(history: Option<&PriceHistory>, from: Option<Date>, last: Date) -> Vec<Gap> {
    let Some(PriceHistory {
        asked_from,
        asked_to,
        first: Some(oldest),
        last: Some(newest),
        ..
    }) = history
    else {
        let first = from.unwrap_or_else(|| default_start(last));
        return Vec::from_iter((first <= last).then_some(Gap {
            first,
            last,
            overlap: None,
        }));
    };
    let before = from.filter(|from| from < asked_from).map(|first| Gap {
        first,
        last: oldest.day,
        overlap: Some(oldest.clone()),
    });
    let after = (last > *asked_to).then(|| Gap {
        first: newest.day,
        last,
        overlap: Some(newest.clone()),
    });
    before.into_iter().chain(after).collect()
}

/// Ten years that end on `last`, which is exactly what one request may cover.
fn default_start(last: Date) -> Date {
    let before = last.saturating_sub(DEFAULT_YEARS.years());
    before.tomorrow().unwrap_or(before)
}

/// Fetches all jobs side by side within the rate limit, and saves each company
/// as soon as it is complete.
pub async fn run(
    store: &mut Store,
    upstox: Arc<Upstox>,
    jobs: Vec<Job>,
    out: &mut impl Write,
) -> Result<Outcome> {
    let mut outcome = Outcome::Good;
    let mut running = JoinSet::new();
    for job in jobs {
        let upstox = Arc::clone(&upstox);
        running.spawn(async move {
            let result = collect(&upstox, &job).await;
            (job.company, result)
        });
    }
    while let Some(finished) = running.join_next().await {
        let (company, result) = finished?;
        let name = name(&company);
        let update = match result {
            Ok(update) => update,
            Err(trouble) => {
                outcome = Outcome::Problems;
                writeln!(out, "{name}: {trouble}")?;
                continue;
            }
        };
        store.save_prices(&company.isin, &update)?;
        if update.replace {
            writeln!(
                out,
                "{name}: past prices have changed at Upstox, as after a split or bonus, so the \
                 whole history was fetched again"
            )?;
        }
        write_state(store, &company, out)?;
        for held in update.fetches.iter().flat_map(|fetch| &fetch.held) {
            writeln!(out, "{name}: {} held back: {}", held.day, held.reason)?;
        }
    }
    Ok(outcome)
}

/// Says how many days are stored for a company, and up to when.
pub fn write_state(store: &Store, company: &CompanySummary, out: &mut impl Write) -> Result<()> {
    if let Some(PriceHistory {
        days,
        last: Some(last),
        asked_to,
        ..
    }) = store.price_history(&company.isin)?
    {
        writeln!(
            out,
            "{}: {days} days stored, the last is {}; up to date to {asked_to}",
            name(company),
            last.day
        )?;
    }
    Ok(())
}

fn name(company: &CompanySummary) -> &str {
    company.symbol.as_deref().unwrap_or(&company.name)
}

/// Why a company's prices were left as they are.
#[derive(Debug, Error)]
enum Trouble {
    #[error(transparent)]
    Source(#[from] UpstoxError),
    /// Not remembered as an answer, because the days would never be asked for
    /// again.
    #[error("Upstox has no prices from {0} to {1}; nothing was changed")]
    NoPrices(Date, Date),
    #[error(
        "past prices at Upstox have changed and now start on {now}, but the stored ones start on \
         {stored}; nothing was changed, so that no older prices are lost"
    )]
    Shorter { now: Date, stored: Date },
}

async fn collect(upstox: &Upstox, job: &Job) -> Result<PriceUpdate, Trouble> {
    let isin: &Isin = &job.company.isin;
    let mut fetches = Vec::new();
    let mut replace = false;
    let mut rescaled = false;
    for gap in &job.gaps {
        let pages = upstox.daily_prices(isin, gap.first, gap.last).await?;
        if let Some(stored) = &gap.overlap {
            let mut bars = pages.iter().flat_map(|page| &page.bars);
            let now = bars.find(|bar| bar.day == stored.day);
            replace |= now.is_none_or(|now| !stored.same_prices(now));
            rescaled |= now.is_some_and(|now| stored.is_rescaled(now));
        }
        fetches.extend(pages);
    }
    if replace {
        fetches = upstox.daily_prices(isin, job.first, job.last).await?;
    }
    let first_bar = fetches
        .iter()
        .flat_map(|fetch| &fetch.bars)
        .map(|bar| bar.day)
        .min();
    let now = first_bar.ok_or(Trouble::NoPrices(job.first, job.last))?;
    if let Some(stored) = job.oldest.filter(|stored| replace && now > *stored) {
        return Err(Trouble::Shorter { now, stored });
    }
    Ok(PriceUpdate {
        asked_from: job.first,
        asked_to: job.last,
        fetches,
        replace,
        rescaled_on: rescaled.then_some(job.last),
    })
}

#[cfg(test)]
mod tests;
