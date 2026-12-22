//! Brings daily prices up to date by asking only for the days that are missing.
//!
//! Every request for more days also covers the stored day next to them. If the
//! price of that day has changed, the source has recalculated its history, for
//! example after a share split, and the whole history is fetched again.

use std::{io::Write, sync::Arc};

use anyhow::{Result, bail};
use jiff::{Timestamp, ToSpan, civil::Date};
use stockstar_core::{DailyBar, Instrument, Isin, PriceFetch, to_india_time};
use stockstar_sources::kite::{Kite, KiteError, Session};
use stockstar_store::{CompanySummary, PriceHistory, PriceUpdate, Store};
use thiserror::Error;
use tokio::task::JoinSet;

use crate::Outcome;

/// How far back the first fetch goes when the user does not say.
const DEFAULT_YEARS: i32 = 10;

/// Trading ends at 15:30, but the closing price is settled later.
const DAY_IS_COMPLETE_AT_HOUR: i8 = 18;

/// Kite adds the trading series to the symbol of a share that is not in the
/// normal one: shares under trading limits, and those of small companies.
/// Filings give the symbol without it.
const SERIES: [&str; 5] = ["BE", "BZ", "SM", "ST", "SZ"];

/// The latest day whose prices will not change any more today.
pub fn last_complete_day(now: Timestamp) -> Date {
    let local = to_india_time(now);
    if local.hour() >= DAY_IS_COMPLETE_AT_HOUR {
        return local.date();
    }
    local.date().yesterday().unwrap_or(local.date())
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
    isin: Isin,
    symbol: String,
    /// The whole range that will be covered afterwards.
    first: Date,
    last: Date,
    gaps: Vec<Gap>,
    /// The first day with a stored price, if there is any.
    oldest: Option<Date>,
}

pub enum Plan {
    UpToDate(Date),
    Fetch(Job),
    NoSymbol,
}

pub fn plan(
    store: &Store,
    company: &CompanySummary,
    from: Option<Date>,
    last: Date,
) -> Result<Plan> {
    let history = store.price_history(&company.isin)?;
    let gaps = missing_days(history.as_ref(), from, last);
    let first = match &history {
        Some(h) => from.map_or(h.asked_from, |from| from.min(h.asked_from)),
        None => gaps.first().map_or(last, |gap| gap.first),
    };
    if gaps.is_empty() {
        return Ok(Plan::UpToDate(history.map_or(last, |h| h.asked_to)));
    }
    let Some(symbol) = company.symbol.clone() else {
        return Ok(Plan::NoSymbol);
    };
    Ok(Plan::Fetch(Job {
        isin: company.isin.clone(),
        symbol,
        first,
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
        let first = from.unwrap_or_else(|| last.saturating_sub(DEFAULT_YEARS.years()));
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

/// Fetches all jobs side by side within Kite's rate limits, and saves each
/// company as soon as it is complete.
pub async fn run(
    store: &mut Store,
    kite: Arc<Kite>,
    session: Arc<Session>,
    jobs: Vec<Job>,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let today = to_india_time(now).date();
    let listed_at = store.instruments_fetched_at()?;
    if listed_at.is_none_or(|at| to_india_time(at).date() != today) {
        // Kite makes a new list each day and may renumber the shares in it.
        store.replace_instruments(&kite.shares(&session).await?, now)?;
    }

    let mut problems = false;
    let mut running = JoinSet::new();
    for job in jobs {
        let Some(share) = find_share(store, &job.symbol)? else {
            problems = true;
            writeln!(
                out,
                "{}: Kite lists no NSE share with this symbol",
                job.symbol
            )?;
            continue;
        };
        if job.oldest.is_none() {
            // Kite gives no ISIN, so the reader has to judge the match.
            writeln!(
                out,
                "{}: matched by symbol to Kite's {}, \"{}\"",
                job.symbol, share.symbol, share.name
            )?;
        }
        let (kite, session) = (Arc::clone(&kite), Arc::clone(&session));
        running.spawn(async move {
            let result = collect(&kite, &session, &job, share).await;
            (job, result)
        });
    }
    while let Some(finished) = running.join_next().await {
        let (job, result) = finished?;
        match result {
            // Every other request would be refused too.
            Err(Trouble::Kite(KiteError::SessionEnded)) => bail!(KiteError::SessionEnded),
            Err(trouble) => {
                problems = true;
                writeln!(out, "{}: {trouble}", job.symbol)?;
            }
            Ok(update) => {
                store.save_prices(&job.isin, &update)?;
                report(store, &job, &update, out)?;
            }
        }
    }
    Ok(if problems {
        Outcome::Problems
    } else {
        Outcome::Good
    })
}

fn find_share(store: &Store, symbol: &str) -> Result<Option<Instrument>> {
    if let Some(share) = store.instrument(symbol)? {
        return Ok(Some(share));
    }
    for series in SERIES {
        if let Some(share) = store.instrument(&format!("{symbol}-{series}"))? {
            return Ok(Some(share));
        }
    }
    Ok(None)
}

/// Why a company's prices were left as they are.
#[derive(Debug, Error)]
enum Trouble {
    #[error(transparent)]
    Kite(#[from] KiteError),
    /// Not remembered as an answer, because the days would never be asked for
    /// again.
    #[error("Kite has no prices from {0} to {1}; nothing was changed")]
    NoPrices(Date, Date),
    #[error(
        "Kite's past prices have changed and now start on {now}, but the stored ones start on \
         {stored}; nothing was changed, so that no older prices are lost"
    )]
    Shorter { now: Date, stored: Date },
}

async fn collect(
    kite: &Kite,
    session: &Session,
    job: &Job,
    share: Instrument,
) -> Result<PriceUpdate, Trouble> {
    let mut fetches = Vec::new();
    let mut replace = false;
    for gap in &job.gaps {
        let pages = kite
            .daily_prices(session, share.token, gap.first, gap.last)
            .await?;
        replace |= gap
            .overlap
            .as_ref()
            .is_some_and(|stored| !still_holds(stored, &pages));
        fetches.extend(pages);
    }
    if replace {
        fetches = kite
            .daily_prices(session, share.token, job.first, job.last)
            .await?;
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
        symbol: share.symbol,
        asked_from: job.first,
        asked_to: job.last,
        fetches,
        replace,
    })
}

fn still_holds(stored: &DailyBar, pages: &[PriceFetch]) -> bool {
    pages
        .iter()
        .flat_map(|page| &page.bars)
        .any(|bar| bar.same_prices(stored))
}

fn report(store: &Store, job: &Job, update: &PriceUpdate, out: &mut impl Write) -> Result<()> {
    if update.replace {
        writeln!(
            out,
            "{}: past prices have changed at Kite, as after a split or bonus, so the whole \
             history was fetched again",
            job.symbol
        )?;
    }
    if let Some(PriceHistory {
        days,
        last: Some(last),
        ..
    }) = store.price_history(&job.isin)?
    {
        writeln!(
            out,
            "{}: {days} days stored, the last is {}",
            job.symbol, last.day
        )?;
    }
    for held in update.fetches.iter().flat_map(|fetch| &fetch.held) {
        writeln!(
            out,
            "{}: {} held back: {}",
            job.symbol, held.day, held.reason
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
