//! Prices of shares in the United States from the open source, which needs no
//! key and is slow. One question gives the prices of ten shares as fast as
//! those of one, so shares that need the same days are fetched together.

use jiff::civil::Weekday;
use stockstar_core::{SYMBOL_PAUSE_DAYS, new_owner_since};
use stockstar_sources::dolthub::MOST_SYMBOLS;

use super::*;

/// The source has every day by then, so a day without prices was a holiday.
const SETTLED_AFTER_DAYS: i32 = 5;

/// How long one question takes, as measured, and how many are asked at a time.
const SECONDS_PER_QUESTION: i32 = 45;
const QUESTIONS_AT_ONCE: i32 = 5;
/// Ninety-five weekdays.
const DAYS_PER_QUESTION: i32 = 133;
/// Thirteen months: all that the prices of a rating need at least, so they come
/// before everything else.
const FIRST_DAYS: i32 = 3 * DAYS_PER_QUESTION;

/// The last weekday that is over in New York. An hour more or less in summer
/// makes no difference, as the source has the prices some hours after the
/// exchanges close.
pub(super) fn last_complete_day(now: Timestamp) -> Date {
    let today = Offset::constant(-5).to_datetime(now).date();
    let mut day = today.yesterday().unwrap_or(today);
    while matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday) {
        day = day.yesterday().unwrap_or(day);
    }
    day
}

/// Whether prices after `asked_to` must be at the source by now.
pub(super) fn is_late(asked_to: Date, last: Date) -> bool {
    asked_to.saturating_add(SETTLED_AFTER_DAYS.days()) < last
}

pub(super) async fn run(
    store: &mut Store,
    dolthub: &DoltHub,
    mut waiting: Vec<Job>,
    totals: &mut Totals,
    out: &mut impl Write,
) -> Result<()> {
    let seconds = seconds_for(&waiting);
    if seconds > 60 {
        writeln!(
            out,
            "The open source for prices in the United States is slow; this takes about {} minutes, \
             or longer when it is busy",
            (seconds + 59) / 60
        )?;
        out.flush()?;
    }
    while !waiting.is_empty() {
        // With a new key the fast source can be there first.
        let mut open = Vec::new();
        for job in waiting {
            let source = store.price_history(&job.share.id)?.and_then(|h| h.source);
            if job.was_fast || source != Some(SourceKind::TwelveData) {
                open.push(job);
            }
        }
        waiting = open;
        if waiting.is_empty() {
            break;
        }
        waiting.iter_mut().for_each(cut);
        waiting.sort_by(|a, b| (&a.ranges, &a.share.id).cmp(&(&b.ranges, &b.share.id)));
        let ranges = waiting[0].ranges.clone();
        let alike = waiting.iter().take(MOST_SYMBOLS);
        let count = alike.take_while(|job| job.ranges == ranges).count();
        let group: Vec<Job> = waiting.drain(..count).collect();
        let ids: Vec<ShareId> = group.iter().map(|job| job.share.id.clone()).collect();
        let stored = group.iter().map(|job| &job.stored);
        let stored = ids.iter().cloned().zip(stored.cloned()).collect();
        let mut pages: BTreeMap<ShareId, Vec<Vec<PriceFetch>>> = BTreeMap::new();
        let mut splits: BTreeMap<ShareId, Option<Date>> = BTreeMap::new();
        let mut trouble = None;
        let mut gap = None;
        for (first, last) in &ranges {
            match dolthub.daily_prices(&ids, *first, *last, &stored).await {
                Ok(found) => {
                    for (share, found) in found.pages {
                        pages.entry(share).or_default().push(found);
                    }
                    for (share, counted) in found.splits {
                        let last = counted.last().map(|split| split.day);
                        let known = splits.entry(share).or_default();
                        *known = last.max(*known);
                    }
                    if let Some(error) = found.trouble {
                        gap.get_or_insert((*first, found.since, error));
                    }
                }
                Err(error) => trouble = Some(error),
            }
        }
        for mut job in group {
            let source = store.price_history(&job.share.id)?.and_then(|h| h.source);
            if !job.was_fast && source == Some(SourceKind::TwelveData) {
                continue;
            }
            let of_no_use = gap
                .as_ref()
                .filter(|(first, since, _)| !joins(&job, *first, *since));
            let error = trouble.as_ref().or(of_no_use.map(|(_, _, error)| error));
            if let Some(error) = error {
                finish(store, &job.share, Err(error.clone().into()), totals, out)?;
                continue;
            }
            let pages = pages.remove(&job.share.id).unwrap_or_default();
            let has_changed = Known::from(&job, &pages).changed || is_given_away(&job, &pages);
            if job.ranges != [job.whole] && has_changed {
                job.whole.0 = job.wanted_from.take().unwrap_or(job.whole.0);
                job.ranges = vec![job.whole];
                waiting.push(job);
                continue;
            }
            if let Some((first, since, _)) = gap {
                job.start(since);
                job.wanted_from.get_or_insert(first);
            }
            let split = splits.get(&job.share.id).copied().flatten();
            let result = judge(&job, pages, split, SETTLED_AFTER_DAYS);
            match (result, &gap) {
                (Ok(step), None) if step.update.wanted_from.is_some() => {
                    waiting.extend(save_step(store, &job.share, &step, totals, out)?);
                }
                (result, _) => finish(store, &job.share, result, totals, out)?,
            }
        }
    }
    Ok(())
}

impl Job {
    fn start(&mut self, day: Date) {
        self.whole.0 = day;
        self.ranges[0].0 = day;
    }
}

/// Leaves the oldest days of a long range for later, so that prices are stored
/// every few minutes and a run that is stopped does not lose all of them. A
/// history that is replaced has to come as a whole.
fn cut(job: &mut Job) {
    let (first, last) = job.ranges[0];
    let most = match job.oldest {
        Some(_) => DAYS_PER_QUESTION * QUESTIONS_AT_ONCE,
        None => FIRST_DAYS,
    };
    let start = last.saturating_sub((most - 1).days());
    let is_replaced = job.ranges == [job.whole] && job.oldest.is_some();
    if first == job.whole.0 && start > first && !is_replaced {
        job.start(start);
        job.wanted_from.get_or_insert(first);
    }
}

/// Stores the newer prices of a share. Gives what to ask for next.
fn save_step(
    store: &mut Store,
    share: &Listing,
    step: &Collected,
    totals: &mut Totals,
    out: &mut impl Write,
) -> Result<Option<Job>> {
    store.add_companies(std::slice::from_ref(share))?;
    store.save_prices(&share.id, &step.update)?;
    totals.held += step.held();
    writeln!(
        out,
        "{}: the prices from {} on are stored, older ones follow",
        share.symbol, step.update.asked_from
    )?;
    write_odd_days(step, out)?;
    out.flush()?;
    plan(store, share, None, step.update.asked_to, false)
}

/// Whether prices that start on `since`, and not on the `first` day that was
/// asked for, reach up to the stored ones, so that no days between are missing
/// and no older ones are lost.
fn joins(job: &Job, first: Date, since: Date) -> bool {
    first == job.whole.0 && job.oldest.is_none_or(|oldest| since <= oldest)
}

/// Whether the symbol went to another company after the stored prices.
pub(super) fn is_given_away(job: &Job, pages: &[Vec<PriceFetch>]) -> bool {
    let since = pages
        .iter()
        .filter_map(|pages| new_owner_since(&known_days(pages)))
        .max();
    since.is_some_and(|since| job.stored.iter().any(|bar| bar.day < since))
}

/// The days for which the source has prices, good or not, oldest first.
fn known_days(pages: &[PriceFetch]) -> Vec<Date> {
    let bars = pages.iter().flat_map(|page| &page.bars).map(|bar| bar.day);
    let held = pages
        .iter()
        .flat_map(|page| &page.held)
        .map(|held| held.day);
    BTreeSet::from_iter(bars.chain(held)).into_iter().collect()
}

fn seconds_for(jobs: &[Job]) -> i32 {
    let days = |(first, last): &Range| (*last - *first).get_days() + 1;
    let longest = jobs.iter().flat_map(|job| &job.ranges).map(days).max();
    let days_per_round = DAYS_PER_QUESTION * QUESTIONS_AT_ONCE;
    let rounds = (longest.unwrap_or(0) + days_per_round - 1) / days_per_round;
    let groups = i32::try_from(jobs.len().div_ceil(MOST_SYMBOLS)).unwrap_or(i32::MAX);
    groups
        .saturating_mul(rounds)
        .saturating_mul(SECONDS_PER_QUESTION)
}

/// Checks the prices of one share. The source has the last days for sure after
/// so many days.
pub(super) fn judge(
    job: &Job,
    mut pages: Vec<Vec<PriceFetch>>,
    split: Option<Date>,
    settled_after_days: i32,
) -> Result<Collected, Trouble> {
    let known = Known::from(job, &pages);
    let replace = replaces(job, &job.ranges, &pages)?;
    let (first, last) = job.whole;
    let newest = by_day(&pages).into_keys().next_back();
    // Everything before the start of this share belongs to another one, so
    // nothing older is wanted.
    let oldest_days = pages.first().map_or(Vec::new(), |pages| known_days(pages));
    let starts_later = |start: &Date| (*start - first).get_days() > SYMBOL_PAUSE_DAYS;
    let is_whole =
        new_owner_since(&oldest_days).is_some() || oldest_days.first().is_some_and(starts_later);
    let wanted_from = job.wanted_from.filter(|_| !is_whole);
    let first = match job.wanted_from {
        Some(wanted) if is_whole => wanted,
        _ => first,
    };
    for pages in &mut pages {
        if let Some(start) = new_owner_since(&known_days(pages)) {
            let mut older = days_of(pages);
            older.retain(|bar| bar.day < start);
            let held = older.iter().map(|bar| HeldBar {
                day: bar.day,
                reason: format!(
                    "the close of {} is from before a long pause that ended on {start}, so it can \
                     belong to another company that had this symbol",
                    bar.close
                ),
            });
            hold(pages, held.collect());
        }
        let odd = out_of_place(&days_of(pages), &[], Market::UnitedStates);
        hold(pages, odd);
    }
    // The source can be late, so the last days are asked for again until it
    // must have them.
    let settled = last.saturating_sub(settled_after_days.days());
    let asked_to = newest
        .map_or(settled, |newest| newest.max(settled))
        .min(last);
    Ok(Collected {
        update: PriceUpdate {
            asked_from: first,
            asked_to: asked_to.max(first),
            wanted_from,
            fetches: pages.into_iter().flatten().collect(),
            replace,
            rescaled_on: split.or(known.rescaled.then_some(last)),
            other_closes: BTreeMap::new(),
            disputed: Vec::new(),
        },
        changed: known.changed,
    })
}
