//! Prices of shares in the United States. One question gives the prices of ten
//! shares as fast as those of one, so shares that need the same days are
//! fetched together.

use jiff::civil::Weekday;
use stockstar_sources::dolthub::MOST_SYMBOLS;

use super::*;

/// The source has every day by then, so a day without prices was a holiday.
const SETTLED_AFTER_DAYS: i32 = 5;

/// How long one question takes, as measured, and how many are asked at a time.
const SECONDS_PER_QUESTION: i32 = 45;
const QUESTIONS_AT_ONCE: i32 = 5;
/// Ninety-five weekdays.
const DAYS_PER_QUESTION: i32 = 133;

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
        waiting.sort_by(|a, b| (&a.ranges, &a.share.id).cmp(&(&b.ranges, &b.share.id)));
        let ranges = waiting[0].ranges.clone();
        let alike = waiting.iter().take(MOST_SYMBOLS);
        let count = alike.take_while(|job| job.ranges == ranges).count();
        let group: Vec<Job> = waiting.drain(..count).collect();
        let ids: Vec<ShareId> = group.iter().map(|job| job.share.id.clone()).collect();
        let mut pages: BTreeMap<ShareId, Vec<Vec<PriceFetch>>> = BTreeMap::new();
        let mut trouble = None;
        let mut gap = None;
        for (first, last) in &ranges {
            match dolthub.daily_prices(&ids, *first, *last).await {
                Ok(found) => {
                    for (share, found) in found.pages {
                        pages.entry(share).or_default().push(found);
                    }
                    if let Some(error) = found.trouble {
                        gap.get_or_insert((*first, found.since, error));
                    }
                }
                Err(error) => trouble = Some(error),
            }
        }
        for mut job in group {
            let result = if let Some(error) = &trouble {
                Err(error.clone().into())
            } else if let Some((_, _, error)) = gap
                .as_ref()
                .filter(|(first, since, _)| !joins(&job, *first, *since))
            {
                Err(error.clone().into())
            } else {
                let pages = pages.remove(&job.share.id).unwrap_or_default();
                if job.ranges != [job.whole] && Known::from(&job, &pages).changed {
                    job.ranges = vec![job.whole];
                    waiting.push(job);
                    continue;
                }
                let wanted_from = gap.as_ref().map(|(first, _, _)| *first);
                if let Some((_, since, _)) = gap {
                    job.whole.0 = since;
                    job.ranges[0].0 = since;
                }
                judge(&job, pages, wanted_from)
            };
            finish(store, &job.share, result, totals, out)?;
        }
    }
    Ok(())
}

/// Whether prices that start on `since`, and not on the `first` day that was
/// asked for, reach up to the stored ones, so that no days between are missing
/// and no older ones are lost.
fn joins(job: &Job, first: Date, since: Date) -> bool {
    first == job.whole.0 && job.oldest.is_none_or(|oldest| since <= oldest)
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

fn judge(
    job: &Job,
    mut pages: Vec<Vec<PriceFetch>>,
    wanted_from: Option<Date>,
) -> Result<Collected, Trouble> {
    let known = Known::from(job, &pages);
    let replace = replaces(job, &job.ranges, &pages)?;
    let (first, last) = job.whole;
    let newest = by_day(&pages).into_keys().next_back();
    for pages in &mut pages {
        let odd = out_of_place(&days_of(pages), &[], Market::UnitedStates);
        hold(pages, odd);
    }
    // The source can be late, so the last days are asked for again until it
    // must have them.
    let settled = last.saturating_sub(SETTLED_AFTER_DAYS.days());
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
            rescaled_on: known.rescaled.then_some(last),
            other_closes: BTreeMap::new(),
            disputed: Vec::new(),
        },
        changed: known.changed,
    })
}
