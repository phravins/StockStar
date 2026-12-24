//! Brings daily prices up to date by asking only for the days that are missing.
//! In India every new price is checked against the trading days of the exchanges
//! and, if the share trades on both, the price on NSE against the one on BSE.
//! In the United States a second source is asked later, on its own.
//!
//! Every request for more days also covers the stored days next to them. If one
//! of those prices has changed, the source has recalculated its history, for
//! example after a share split, and the whole history is fetched again.

mod compared;
mod fast;
mod united_states;

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    sync::Arc,
};

use anyhow::Result;
use jiff::{Timestamp, ToSpan, civil::Date, tz::Offset};
use rust_decimal::Decimal;
use stockstar_core::{
    DailyBar, Disputed, HeldBar, Isin, Listing, Market, PriceFetch, ShareId, SourceKind, Venue,
    before_listing, compare, last_jump, out_of_place, rating::since_last_jump, to_india_time,
};
use stockstar_sources::{
    dolthub::{DoltHub, DoltHubError},
    twelvedata::{TwelveData, TwelveDataError},
    upstox::{Exchange, Upstox, UpstoxError},
};
use stockstar_store::{PriceHistory, PriceUpdate, Store};
use thiserror::Error;
use tokio::task::JoinSet;

pub use compared::{compare as compare_later, is_due as is_comparison_due};

use crate::Outcome;

/// How far back the first fetch goes when the user does not say. Upstox and
/// Twelve Data give ten years at once; DoltHub is far slower.
const fn default_years(source: SourceKind) -> i32 {
    match source {
        SourceKind::DoltHub => 5,
        _ => 10,
    }
}

/// How many days before the last stored one are fetched again. It gives the
/// comparison with BSE some known days next to the new ones.
const KNOWN_DAYS: i32 = 30;

/// Shares that are fetched at the same time. The rate limit decides the speed,
/// so more would only leave more of them unfinished when the user stops.
const AT_ONCE: usize = 4;

/// The latest day whose prices can be asked for. Upstox adds a day to its
/// history only after that day is over in India.
pub fn last_complete_day(market: Market, now: Timestamp) -> Date {
    match market {
        Market::India => {
            let today = to_india_time(now).date();
            today.yesterday().unwrap_or(today)
        }
        Market::UnitedStates => united_states::last_complete_day(now),
    }
}

/// Whether later days should be there but have not been fetched.
pub fn is_stale(market: Market, history: &PriceHistory, now: Timestamp) -> bool {
    let last = last_complete_day(market, now);
    match market {
        Market::India => history.asked_to < last,
        // After a holiday the last day stays without prices for a while.
        Market::UnitedStates => united_states::is_late(history.asked_to, last),
    }
}

/// Whether there is a day that is over and was not asked for, or older prices
/// that the source still owes.
pub fn is_behind(market: Market, history: &PriceHistory, now: Timestamp) -> bool {
    history.asked_to < last_complete_day(market, now) || history.wanted_from.is_some()
}

/// Where the prices of a share come from. Prices in the United States come from
/// Twelve Data for a user `with_key`.
fn source_of(venue: Venue, with_key: bool) -> SourceKind {
    if venue.on_nse() {
        SourceKind::UpstoxApi
    } else if venue.on_bse() {
        SourceKind::UpstoxBse
    } else if with_key {
        SourceKind::TwelveData
    } else {
        SourceKind::DoltHub
    }
}

/// The services that prices come from.
#[derive(Clone)]
pub struct Desks {
    pub upstox: Arc<Upstox>,
    /// Needs a key of the user.
    pub twelvedata: Option<TwelveData>,
    pub dolthub: DoltHub,
}

/// The first and last day of a range, both included.
type Range = (Date, Date);

/// One share that needs prices.
#[derive(Debug, Clone)]
pub struct Job {
    share: Listing,
    /// The whole range that will be covered afterwards.
    whole: Range,
    /// The day from which prices are wanted, if that is before the whole range,
    /// so that the rest has to follow.
    wanted_from: Option<Date>,
    /// What to ask for now, which is the whole range or the ends of it.
    ranges: Vec<Range>,
    /// The stored days in these ranges, which must not have changed.
    stored: Vec<DailyBar>,
    /// The first day with a stored price, if there is any.
    oldest: Option<Date>,
    /// Whether the stored prices are from another source, as when a share that
    /// was only on BSE comes to NSE. They are replaced as a whole.
    moved: bool,
    /// Whether the stored prices are from Twelve Data.
    was_fast: bool,
}

/// Works out what to ask for. Gives `None` when nothing is missing.
pub fn plan(
    store: &Store,
    share: &Listing,
    from: Option<Date>,
    last: Date,
    with_key: bool,
) -> Result<Option<Job>> {
    let history = store.price_history(&share.id)?;
    let market = share.id.market();
    let source = history.as_ref().and_then(|history| history.source);
    let source_now = source_of(share.venue, with_key);
    let moved = source.is_some_and(|source| source != source_now);
    let mut first = match &history {
        Some(history) => {
            let wanted = history.wanted_from.unwrap_or(history.asked_from);
            from.map_or(wanted, |from| from.min(wanted))
        }
        None => from.unwrap_or_else(|| default_start(source_now, last)),
    };
    if moved && source_now == SourceKind::TwelveData {
        first = first.min(default_start(source_now, last));
    }
    let whole = (first, last);
    let ranges = match &history {
        Some(history) if moved && last <= history.asked_to && history.wanted_from.is_none() => {
            Vec::new()
        }
        Some(_) if moved => vec![whole],
        Some(history) => missing(market, history, whole),
        None => Vec::from_iter((first <= last).then_some(whole)),
    };
    let Some((start, _)) = ranges.first() else {
        return Ok(None);
    };
    let mut stored = store.prices_since(&share.id, *start)?;
    stored.retain(|bar| !moved && ranges.iter().any(|range| holds(range, bar.day)));
    Ok(Some(Job {
        share: share.clone(),
        whole,
        wanted_from: None,
        ranges,
        stored,
        oldest: history.and_then(|h| h.first).map(|bar| bar.day),
        moved,
        was_fast: source == Some(SourceKind::TwelveData),
    }))
}

fn holds((first, last): &Range, day: Date) -> bool {
    (*first..=*last).contains(&day)
}

/// The ranges that are not stored yet, each with some stored days next to it.
fn missing(market: Market, history: &PriceHistory, whole: Range) -> Vec<Range> {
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
    let doubtful = market == Market::India && held.chain(disputed).any(in_doubt);
    if doubtful || (earlier && later && known_from <= known_to) {
        return vec![whole];
    }
    let before = earlier.then_some((first, known_to.min(last)));
    let after = later.then_some((known_from.max(first), last));
    before.into_iter().chain(after).collect()
}

/// Whole years that end on `last`. Ten of them are exactly what one request to
/// Upstox may cover.
fn default_start(source: SourceKind, last: Date) -> Date {
    let before = last.saturating_sub(default_years(source).years());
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
    /// Whether older prices of a share are still missing.
    partial: bool,
}

/// Fetches a few shares at a time within the rate limit, and saves each one as
/// soon as it is complete. A run that is stopped goes on from there next time.
pub async fn run(
    store: &mut Store,
    desks: Desks,
    jobs: Vec<Job>,
    out: &mut impl Write,
) -> Result<Outcome> {
    let count = jobs.len();
    let (jobs, elsewhere): (Vec<_>, Vec<_>) = jobs
        .into_iter()
        .partition(|job| job.share.id.market() == Market::India);
    let mut totals = Totals::default();
    if !jobs.is_empty() {
        in_india(store, desks.upstox, jobs, &mut totals, out).await?;
    }
    let elsewhere = match &desks.twelvedata {
        Some(twelvedata) => fast::run(store, twelvedata, elsewhere, &mut totals, out).await?,
        None => elsewhere,
    };
    if !elsewhere.is_empty() {
        united_states::run(store, &desks.dolthub, elsewhere, &mut totals, out).await?;
    }
    if count > 1 {
        writeln!(
            out,
            "\n{} shares brought up to date, {} not; {} prices held back, {} far from the price on BSE",
            totals.done, totals.failed, totals.held, totals.disputed
        )?;
    }
    Ok(if totals.failed == 0 && !totals.partial {
        Outcome::Good
    } else {
        Outcome::Problems
    })
}

async fn in_india(
    store: &mut Store,
    upstox: Arc<Upstox>,
    jobs: Vec<Job>,
    totals: &mut Totals,
    out: &mut impl Write,
) -> Result<()> {
    let market = match market_days(store, &upstox, &jobs).await {
        Ok(days) => Arc::new(days),
        Err(error) => {
            writeln!(
                out,
                "the trading days of NSE could not be fetched, so no prices of India were changed: {error}"
            )?;
            totals.failed += u32::try_from(jobs.len()).unwrap_or(u32::MAX);
            return Ok(());
        }
    };
    let count = jobs.len();
    let mut requests_left: usize = jobs.iter().map(|job| requests_for(&job.share)).sum();
    let mut waiting = jobs.into_iter();
    let mut running = JoinSet::new();
    let mut place = 0;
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
        requests_left -= requests_for(&share);
        place += 1;
        if count > AT_ONCE {
            // One request a second.
            let minutes = requests_left.div_ceil(60);
            write!(out, "[{place} of {count}, {minutes} min left] ")?;
        }
        finish(store, &share, result, totals, out)?;
    }
    Ok(())
}

/// Shares on both exchanges need a second request for the comparison.
fn requests_for(share: &Listing) -> usize {
    1 + usize::from(share.venue == Venue::NseAndBse)
}

/// Saves the prices of one share, or says why there are none.
fn finish(
    store: &mut Store,
    share: &Listing,
    result: Result<Collected, Trouble>,
    totals: &mut Totals,
    out: &mut impl Write,
) -> Result<()> {
    match result {
        Ok(collected) => {
            store.add_companies(std::slice::from_ref(share))?;
            store.save_prices(&share.id, &collected.update)?;
            totals.done += 1;
            totals.held += collected.held();
            totals.disputed += collected.update.disputed.len();
            totals.partial |= collected.update.wanted_from.is_some();
            write_result(store, share, &collected, out)?;
        }
        Err(trouble) => {
            totals.failed += 1;
            writeln!(out, "{}: {trouble}", share.symbol)?;
            let history = store.price_history(&share.id)?;
            if let Some(part) = history.filter(|history| history.wanted_from.is_some()) {
                writeln!(
                    out,
                    "  the prices from {} on are stored; {}",
                    part.asked_from,
                    go_on(share)
                )?;
            }
        }
    }
    out.flush()?;
    Ok(())
}

fn write_result(
    store: &Store,
    share: &Listing,
    collected: &Collected,
    out: &mut impl Write,
) -> Result<()> {
    write_state(store, share, out)?;
    write_odd_days(collected, out)?;
    if collected.update.wanted_from.is_some() {
        writeln!(
            out,
            "  the source is busy and gave no prices before {}; {}",
            collected.update.asked_from,
            go_on(share)
        )?;
    }
    Ok(())
}

/// What was unusual about the prices that came now.
fn write_odd_days(collected: &Collected, out: &mut impl Write) -> Result<()> {
    if collected.changed {
        writeln!(
            out,
            "  past prices have changed at the source, as after a split or bonus, so the whole \
             history was fetched again"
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

/// How to get the prices that the source did not give this time.
fn go_on(share: &Listing) -> String {
    let name = share.id.typed(&share.symbol);
    format!("run `stockstar fetch {name}` later to go on from there")
}

fn days(count: usize) -> String {
    match count {
        1 => "1 day".to_owned(),
        count => format!("{count} days"),
    }
}

/// Says how many days are stored for a share, and up to when.
pub fn write_state(store: &Store, share: &Listing, out: &mut impl Write) -> Result<()> {
    let Some(history) = store.price_history(&share.id)? else {
        return Ok(());
    };
    let last = history.last.map_or("none can be used".to_owned(), |last| {
        format!("the last is {}", last.day)
    });
    write!(
        out,
        "{}: {} stored, {last}; up to date to {}",
        share.symbol,
        days(history.days as usize),
        history.asked_to,
    )?;
    match share.venue {
        Venue::NseAndBse => writeln!(out, ", {} compared with BSE", history.compared_days)?,
        Venue::Nse | Venue::Bse => {
            writeln!(out, ", only on {}", share.traded_on())?;
        }
        _ => {
            write!(out, ", {}", share.traded_on())?;
            if history.compared_days > 0 {
                write!(out, ", {} compared with DoltHub", history.compared_days)?;
            }
            writeln!(out)?;
        }
    }
    write_jump(store, &share.id, out)
}

/// Names the last day on which the price moved further than is usual.
pub fn write_jump(store: &Store, share: &ShareId, out: &mut impl Write) -> Result<()> {
    let bars = store.prices_since(share, Date::MIN)?;
    let (after, _) = since_last_jump(&bars, share.market());
    let before = bars[..bars.len() - after.len()].last();
    if let (Some(before), Some(after)) = (before, after.first()) {
        let meaning = match share.market() {
            Market::India => {
                "as in a demerger, an unadjusted split or a long suspension: do not compare the \
                 prices before and after it"
            }
            Market::UnitedStates => {
                "by real news, or by a split that the source does not list: look it up before you \
                 compare the prices before and after it"
            }
        };
        writeln!(
            out,
            "  jump from {} on {} to {} on {}, {meaning}",
            before.close, before.day, after.open, after.day
        )?;
    }
    Ok(())
}

/// Why a share's prices were left as they are.
#[derive(Debug, Error)]
enum Trouble {
    #[error(transparent)]
    Upstox(#[from] UpstoxError),
    #[error(transparent)]
    DoltHub(#[from] DoltHubError),
    #[error(transparent)]
    TwelveData(#[from] TwelveDataError),
    #[error("{0} has no ISIN")]
    NoIsin(ShareId),
    /// Not remembered as an answer, because the days would never be asked for
    /// again.
    #[error("the source has no prices from {0} to {1}; nothing was changed")]
    NoPrices(Date, Date),
    #[error(
        "past prices at the source have changed and now start on {now}, but the stored ones start on \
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

/// What the stored days show about the pages that were fetched now.
struct Known {
    changed: bool,
    rescaled: bool,
}

impl Known {
    fn from(job: &Job, pages: &[Vec<PriceFetch>]) -> Self {
        let now = by_day(pages);
        let same = |stored: &DailyBar| {
            now.get(&stored.day)
                .is_some_and(|now| stored.same_prices(now))
        };
        let rescaled = |stored: &DailyBar| {
            let now = now.get(&stored.day);
            now.is_some_and(|now| stored.is_rescaled(now))
        };
        Self {
            changed: !job.stored.iter().all(same),
            rescaled: job.stored.iter().any(rescaled),
        }
    }
}

fn by_day(pages: &[Vec<PriceFetch>]) -> BTreeMap<Date, DailyBar> {
    let bars = pages.iter().flatten().flat_map(|fetch| &fetch.bars);
    bars.map(|bar| (bar.day, bar.clone())).collect()
}

/// Whether the pages replace the stored history, after a check that no older
/// prices are lost by that.
fn replaces(job: &Job, ranges: &[Range], pages: &[Vec<PriceFetch>]) -> Result<bool, Trouble> {
    let replace = ranges == [job.whole] && job.oldest.is_some();
    let (first, last) = job.whole;
    let now = by_day(pages).into_keys().next();
    let now = now.ok_or(Trouble::NoPrices(first, last))?;
    let longer = |stored: &Date| replace && !job.moved && now > *stored;
    match job.oldest.filter(longer) {
        Some(stored) => Err(Trouble::Shorter { now, stored }),
        None => Ok(replace),
    }
}

async fn collect(
    upstox: &Upstox,
    market: &BTreeSet<Date>,
    job: &Job,
) -> Result<Collected, Trouble> {
    let share = &job.share;
    let isin: &Isin = &share.id.isin().ok_or(Trouble::NoIsin(share.id.clone()))?;
    let exchange = if share.venue.on_nse() {
        Exchange::Nse
    } else {
        Exchange::Bse
    };
    let mut ranges = job.ranges.clone();
    let mut pages = Vec::new();
    for (first, last) in &ranges {
        pages.push(upstox.daily_prices(exchange, isin, *first, *last).await?);
    }
    let known = Known::from(job, &pages);
    // What a jump means shows only next to the rest of the history.
    let jumped = pages
        .iter()
        .any(|pages| last_jump(&days_of(pages)).is_some());
    let (first, last) = job.whole;
    if (known.changed || jumped) && ranges != [job.whole] {
        ranges = vec![job.whole];
        pages = vec![upstox.daily_prices(exchange, isin, first, last).await?];
    }
    let replace = replaces(job, &ranges, &pages)?;

    let mut other_closes = BTreeMap::new();
    let mut disputed = Vec::new();
    for (range, pages) in ranges.iter().zip(&mut pages) {
        hold_closed_days(pages, market);
        if share.venue != Venue::NseAndBse {
            let odd = out_of_place(&days_of(pages), &[], Market::India);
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
        let near = comparison.days.iter().map(|(day, _)| *day);
        let near: Vec<Date> = near.filter(|day| !far.contains(day)).collect();
        let rest = out_of_place(&days_of(pages), &near, Market::India);
        let gone: BTreeSet<Date> = rest.iter().map(|held| held.day).collect();
        comparison.days.retain(|(day, _)| !gone.contains(day));
        comparison.disputed.retain(|two| !gone.contains(&two.day));
        other_closes.extend::<Vec<(Date, Decimal)>>(comparison.days);
        disputed.extend(comparison.disputed);
        hold(pages, rest);
    }
    Ok(Collected {
        update: PriceUpdate {
            asked_from: first,
            asked_to: last,
            wanted_from: None,
            fetches: pages.into_iter().flatten().collect(),
            replace,
            rescaled_on: known.rescaled.then_some(last),
            other_closes,
            disputed,
        },
        changed: known.changed,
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
        reason: format!(
            "the exchanges were closed, but there is a close of {}",
            bar.close
        ),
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
