//! Brings daily prices up to date by asking only for the days that are missing,
//! and checks every new price against the trading days of NSE and the price of
//! the same share on BSE.
//!
//! Every request for more days also covers the stored days next to them. If one
//! of those prices has changed, the source has recalculated its history, for
//! example after a share split, and the whole history is fetched again.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    sync::Arc,
};

use anyhow::Result;
use jiff::{Timestamp, ToSpan, civil::Date};
use stockstar_core::{
    DailyBar, HeldBar, Isin, Listing, PriceFetch, before_listing, compare, last_jump, out_of_place,
    rating::since_last_jump, to_india_time,
};
use stockstar_sources::upstox::{Exchange, Upstox, UpstoxError};
use stockstar_store::{PriceHistory, PriceUpdate, Store};
use thiserror::Error;
use tokio::task::JoinSet;

use crate::Outcome;

/// How far back the first fetch goes when the user does not say.
const DEFAULT_YEARS: i32 = 10;

/// How many days before the last stored one are fetched again. It gives the
/// comparison with BSE some known days next to the new ones.
const KNOWN_DAYS: i32 = 30;

/// Shares that are fetched at the same time. The rate limit decides the speed,
/// so more would only leave more of them unfinished when the user stops.
const AT_ONCE: usize = 4;

/// The latest day whose prices can be asked for. Upstox adds a day to its
/// history only after that day is over in India.
pub fn last_complete_day(now: Timestamp) -> Date {
    let today = to_india_time(now).date();
    today.yesterday().unwrap_or(today)
}

/// The first and last day of a range, both included.
type Range = (Date, Date);

/// One share that needs prices.
#[derive(Debug, Clone)]
pub struct Job {
    share: Listing,
    /// The whole range that will be covered afterwards.
    whole: Range,
    /// What to ask for now, which is the whole range or the ends of it.
    ranges: Vec<Range>,
    /// The stored days in these ranges, which must not have changed.
    stored: Vec<DailyBar>,
    /// The first day with a stored price, if there is any.
    oldest: Option<Date>,
}

/// Works out what to ask for. Gives `None` when nothing is missing.
pub fn plan(store: &Store, share: &Listing, from: Option<Date>, last: Date) -> Result<Option<Job>> {
    let history = store.price_history(&share.isin)?;
    let first = match &history {
        Some(history) => from.map_or(history.asked_from, |from| from.min(history.asked_from)),
        None => from.unwrap_or_else(|| default_start(last)),
    };
    let whole = (first, last);
    let ranges = match &history {
        Some(history) => missing(history, whole),
        None => Vec::from_iter((first <= last).then_some(whole)),
    };
    let Some((start, _)) = ranges.first() else {
        return Ok(None);
    };
    let mut stored = store.prices_since(&share.isin, *start)?;
    stored.retain(|bar| ranges.iter().any(|range| holds(range, bar.day)));
    Ok(Some(Job {
        share: share.clone(),
        whole,
        ranges,
        stored,
        oldest: history.and_then(|h| h.first).map(|bar| bar.day),
    }))
}

fn holds((first, last): &Range, day: Date) -> bool {
    (*first..=*last).contains(&day)
}

/// The ranges that are not stored yet, each with some stored days next to it.
fn missing(history: &PriceHistory, whole: Range) -> Vec<Range> {
    let (first, last) = whole;
    let (earlier, later) = (first < history.asked_from, last > history.asked_to);
    if !earlier && !later {
        return Vec::new();
    }
    let (Some(oldest), Some(newest)) = (&history.first, &history.last) else {
        return vec![whole];
    };
    let known_from = newest.day.saturating_sub(KNOWN_DAYS.days());
    let known_to = oldest.day.saturating_add(KNOWN_DAYS.days());
    // The two exchanges may apply a split on different days. Until both have,
    // the days since then are in doubt, and all of them are judged again.
    let in_doubt = |day: Date| (later && day >= known_from) || (earlier && day <= known_to);
    let held = history.held.iter().map(|held| held.day);
    let disputed = history.disputed.iter().map(|disputed| disputed.day);
    if held.chain(disputed).any(in_doubt) || (earlier && later && known_from <= known_to) {
        return vec![whole];
    }
    let before = earlier.then_some((first, known_to.min(last)));
    let after = later.then_some((known_from.max(first), last));
    before.into_iter().chain(after).collect()
}

/// Ten years that end on `last`, which is exactly what one request may cover.
fn default_start(last: Date) -> Date {
    let before = last.saturating_sub(DEFAULT_YEARS.years());
    before.tomorrow().unwrap_or(before)
}

/// Gives the days on which the market was open, after fetching the ones that
/// the jobs need and the store does not have.
async fn market_days(store: &mut Store, upstox: &Upstox, jobs: &[Job]) -> Result<BTreeSet<Date>> {
    let known = store.market_days()?;
    let first = jobs.iter().map(|job| job.whole.0).min();
    let last = jobs.iter().map(|job| job.whole.1).max();
    let (Some(first), Some(last)) = (first, last) else {
        return Ok(BTreeSet::new());
    };
    let mut ranges = Vec::new();
    match (known.first(), known.last()) {
        (Some(oldest), Some(newest)) => {
            if first < *oldest {
                ranges.push((first, oldest.yesterday()?));
            }
            if last > *newest {
                ranges.push((newest.tomorrow()?, last));
            }
        }
        _ => ranges.push((first, last)),
    }
    let mut days = BTreeSet::from_iter(known);
    for (first, last) in ranges {
        let found = upstox.market_days(first, last).await?;
        store.save_market_days(&found)?;
        days.extend(found);
    }
    Ok(days)
}

/// What a run did, for the last line.
#[derive(Default)]
struct Totals {
    done: u32,
    failed: u32,
    held: usize,
    disputed: usize,
}

/// Fetches a few shares at a time within the rate limit, and saves each one as
/// soon as it is complete. A run that is stopped goes on from there next time.
pub async fn run(
    store: &mut Store,
    upstox: Arc<Upstox>,
    jobs: Vec<Job>,
    out: &mut impl Write,
) -> Result<Outcome> {
    let market = match market_days(store, &upstox, &jobs).await {
        Ok(days) => Arc::new(days),
        Err(error) => {
            writeln!(
                out,
                "the trading days of NSE could not be fetched, so nothing was changed: {error}"
            )?;
            return Ok(Outcome::Problems);
        }
    };
    let count = jobs.len();
    let mut requests_left: usize = jobs
        .iter()
        .map(|job| 1 + usize::from(job.share.on_bse))
        .sum();
    let mut waiting = jobs.into_iter();
    let mut running = JoinSet::new();
    let mut totals = Totals::default();
    loop {
        while running.len() < AT_ONCE
            && let Some(job) = waiting.next()
        {
            let (upstox, market) = (Arc::clone(&upstox), Arc::clone(&market));
            running.spawn(async move {
                let result = collect(&upstox, &market, &job).await;
                (job.share, result)
            });
        }
        let Some(finished) = running.join_next().await else {
            break;
        };
        let (share, result) = finished?;
        requests_left -= 1 + usize::from(share.on_bse);
        if count > AT_ONCE {
            let place = totals.done + totals.failed + 1;
            // One request a second.
            let minutes = requests_left.div_ceil(60);
            write!(out, "[{place} of {count}, {minutes} min left] ")?;
        }
        match result {
            Ok(collected) => {
                store.add_companies(std::slice::from_ref(&share))?;
                store.save_prices(&share.isin, &collected.update)?;
                totals.done += 1;
                totals.held += collected.held();
                totals.disputed += collected.update.disputed.len();
                write_result(store, &share, &collected, out)?;
            }
            Err(trouble) => {
                totals.failed += 1;
                writeln!(out, "{}: {trouble}", share.symbol)?;
            }
        }
        out.flush()?;
    }
    if count > 1 {
        writeln!(
            out,
            "\n{} shares brought up to date, {} not; {} prices held back, {} far from the price on BSE",
            totals.done, totals.failed, totals.held, totals.disputed
        )?;
    }
    Ok(if totals.failed == 0 {
        Outcome::Good
    } else {
        Outcome::Problems
    })
}

fn write_result(
    store: &Store,
    share: &Listing,
    collected: &Collected,
    out: &mut impl Write,
) -> Result<()> {
    write_state(store, share, out)?;
    if collected.changed {
        writeln!(
            out,
            "  past prices have changed at Upstox, as after a split or bonus, so the whole history \
             was fetched again"
        )?;
    }
    let held: Vec<_> = collected
        .update
        .fetches
        .iter()
        .flat_map(|fetch| &fetch.held)
        .collect();
    if let Some(first) = held.first() {
        writeln!(
            out,
            "  {} held back, from {}: {}",
            days(held.len()),
            first.day,
            first.reason
        )?;
    }
    if let Some(first) = collected.update.disputed.first() {
        writeln!(
            out,
            "  {} far from the price on BSE, from {}: {} here and {} there",
            days(collected.update.disputed.len()),
            first.day,
            first.close,
            first.other_close
        )?;
    }
    Ok(())
}

fn days(count: usize) -> String {
    match count {
        1 => "1 day".to_owned(),
        count => format!("{count} days"),
    }
}

/// Says how many days are stored for a share, and up to when.
pub fn write_state(store: &Store, share: &Listing, out: &mut impl Write) -> Result<()> {
    let Some(history) = store.price_history(&share.isin)? else {
        return Ok(());
    };
    let last = history.last.map_or("none can be used".to_owned(), |last| {
        format!("the last is {}", last.day)
    });
    writeln!(
        out,
        "{}: {} stored, {last}; up to date to {}, {} compared with BSE",
        share.symbol,
        days(history.days as usize),
        history.asked_to,
        history.compared_days
    )?;
    write_jump(store, &share.isin, out)
}

/// Names the last day on which the price moved further than trading allows.
pub fn write_jump(store: &Store, isin: &Isin, out: &mut impl Write) -> Result<()> {
    let bars = store.prices_since(isin, Date::MIN)?;
    let (after, _) = since_last_jump(&bars);
    let before = bars[..bars.len() - after.len()].last();
    if let (Some(before), Some(after)) = (before, after.first()) {
        writeln!(
            out,
            "  jump from {} on {} to {} on {}, as in a demerger, an unadjusted split or a long suspension: do not \
             compare the prices before and after it",
            before.close, before.day, after.open, after.day
        )?;
    }
    Ok(())
}

/// Why a share's prices were left as they are.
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

/// The checked prices of one share, ready to store.
struct Collected {
    update: PriceUpdate,
    /// Whether stored prices are not the same any more at the source.
    changed: bool,
}

impl Collected {
    fn held(&self) -> usize {
        self.update
            .fetches
            .iter()
            .map(|fetch| fetch.held.len())
            .sum()
    }
}

async fn collect(
    upstox: &Upstox,
    market: &BTreeSet<Date>,
    job: &Job,
) -> Result<Collected, Trouble> {
    let isin = &job.share.isin;
    let mut ranges = job.ranges.clone();
    let mut pages = Vec::new();
    for (first, last) in &ranges {
        pages.push(
            upstox
                .daily_prices(Exchange::Nse, isin, *first, *last)
                .await?,
        );
    }
    let bars = |pages: &[Vec<PriceFetch>]| -> BTreeMap<Date, DailyBar> {
        let bars = pages.iter().flatten().flat_map(|fetch| &fetch.bars);
        bars.map(|bar| (bar.day, bar.clone())).collect()
    };
    let now = bars(&pages);
    let same = |stored: &DailyBar| {
        now.get(&stored.day)
            .is_some_and(|now| stored.same_prices(now))
    };
    let rescaled = |stored: &DailyBar| {
        let now = now.get(&stored.day);
        now.is_some_and(|now| stored.is_rescaled(now))
    };
    let changed = !job.stored.iter().all(same);
    let rescaled = job.stored.iter().any(rescaled);
    // What a jump means shows only next to the rest of the history.
    let jumped = pages
        .iter()
        .any(|pages| last_jump(&days_of(pages)).is_some());
    let (first, last) = job.whole;
    if (changed || jumped) && ranges != [job.whole] {
        ranges = vec![job.whole];
        pages = vec![
            upstox
                .daily_prices(Exchange::Nse, isin, first, last)
                .await?,
        ];
    }
    let replace = ranges == [job.whole] && job.oldest.is_some();
    let now = bars(&pages).into_keys().next();
    let now = now.ok_or(Trouble::NoPrices(first, last))?;
    if let Some(stored) = job.oldest.filter(|stored| replace && now > *stored) {
        return Err(Trouble::Shorter { now, stored });
    }

    let mut compared = BTreeSet::new();
    let mut disputed = Vec::new();
    for (range, pages) in ranges.iter().zip(&mut pages) {
        hold_closed_days(pages, market);
        if !job.share.on_bse {
            let odd = out_of_place(&days_of(pages), &[]);
            hold(pages, odd);
            continue;
        }
        let other = match upstox
            .daily_prices(Exchange::Bse, isin, range.0, range.1)
            .await
        {
            // Listed there only for a part of the time, or under another ISIN.
            Err(UpstoxError::UnknownShare) => Vec::new(),
            other => other?,
        };
        let other = days_of(&other);
        // Only a whole history shows when the share started.
        if *range == job.whole {
            let older = before_listing(&days_of(pages), &other);
            hold(pages, older);
        }
        let mut comparison = compare(&days_of(pages), &other);
        hold(pages, comparison.wrong);
        let far: BTreeSet<Date> = comparison.disputed.iter().map(|two| two.day).collect();
        let near = comparison.days.iter().filter(|day| !far.contains(day));
        let rest = out_of_place(&days_of(pages), &near.copied().collect::<Vec<_>>());
        let gone: BTreeSet<Date> = rest.iter().map(|held| held.day).collect();
        comparison.days.retain(|day| !gone.contains(day));
        comparison.disputed.retain(|two| !gone.contains(&two.day));
        compared.extend(comparison.days);
        disputed.extend(comparison.disputed);
        hold(pages, rest);
    }
    Ok(Collected {
        update: PriceUpdate {
            asked_from: first,
            asked_to: last,
            fetches: pages.into_iter().flatten().collect(),
            replace,
            rescaled_on: rescaled.then_some(last),
            compared,
            disputed,
        },
        changed,
    })
}

fn days_of(pages: &[PriceFetch]) -> Vec<DailyBar> {
    let bars = pages.iter().flat_map(|fetch| &fetch.bars);
    bars.cloned().collect()
}

/// Holds back prices for days on which there was no trading. Days after the
/// last known trading day are left alone, because the index may come later than
/// the prices.
fn hold_closed_days(pages: &mut [PriceFetch], market: &BTreeSet<Date>) {
    let Some(latest) = market.last() else {
        return;
    };
    let bars = pages.iter().flat_map(|fetch| &fetch.bars);
    let closed = bars.filter(|bar| bar.day < *latest && !market.contains(&bar.day));
    let held = closed.map(|bar| HeldBar {
        day: bar.day,
        reason: format!("NSE was closed, but there is a close of {}", bar.close),
    });
    hold(pages, held.collect());
}

/// Moves these days from the prices to the ones that are held back.
fn hold(pages: &mut [PriceFetch], held: Vec<HeldBar>) {
    let mut held: BTreeMap<Date, HeldBar> = held.into_iter().map(|held| (held.day, held)).collect();
    for fetch in pages {
        fetch.bars.retain(|bar| match held.remove(&bar.day) {
            Some(day) => {
                fetch.held.push(day);
                false
            }
            None => true,
        });
        fetch.held.sort_by_key(|held| held.day);
    }
}

#[cfg(test)]
mod tests;
