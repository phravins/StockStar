//! Prices of shares in the United States from Twelve Data, for users with a
//! key. Ten years of one share are one request.

use std::collections::VecDeque;

use super::{
    united_states::{is_given_away, judge},
    *,
};

/// The source has a day by the next morning, so after that a day without
/// prices was a holiday.
const SETTLED_AFTER_DAYS: i32 = 1;

/// Fetches these prices, and gives the jobs that are left for the open source:
/// shares that Twelve Data does not have, and all of them when it takes no more
/// requests.
pub(super) async fn run(
    store: &mut Store,
    twelvedata: &TwelveData,
    jobs: Vec<Job>,
    totals: &mut Totals,
    out: &mut impl Write,
) -> Result<Vec<Job>> {
    let count = jobs.len();
    let mut waiting = VecDeque::from(jobs);
    let mut running = JoinSet::new();
    let mut left = Vec::new();
    let mut place = 0;
    // Why the service is of no use for the rest of this run.
    let mut closed: Option<TwelveDataError> = None;
    loop {
        while running.len() < AT_ONCE
            && closed.is_none()
            && let Some(job) = waiting.pop_front()
        {
            let twelvedata = twelvedata.clone();
            running.spawn(async move {
                let result = collect(&twelvedata, &job).await;
                (job, result)
            });
        }
        let Some(finished) = running.join_next().await else {
            break;
        };
        let (job, result) = finished?;
        place += 1;
        let trouble = match &result {
            Err(Trouble::TwelveData(error)) => Some(error.clone()),
            _ => None,
        };
        if let Some(error) = trouble {
            let is_closed = matches!(error, TwelveDataError::BadKey | TwelveDataError::UsedUp);
            if is_closed && closed.is_none() {
                writeln!(out, "{error}")?;
                closed = Some(error.clone());
            }
            // A history from here is better a little older than fetched anew from
            // a source that takes minutes for it.
            if error.is_about_the_share() || (is_closed && !job.was_fast) {
                left.extend(for_the_open_source(store, &job)?);
                continue;
            }
        }
        if count > AT_ONCE {
            write!(out, "[{place} of {count}] ")?;
        }
        finish(store, &job.share, result, totals, out)?;
    }
    if let Some(error) = closed {
        for job in waiting {
            if job.was_fast {
                finish(store, &job.share, Err(error.clone().into()), totals, out)?;
            } else {
                left.extend(for_the_open_source(store, &job)?);
            }
        }
    }
    Ok(left)
}

/// The same days once more, as they are to be asked for at the open source.
fn for_the_open_source(store: &Store, job: &Job) -> Result<Option<Job>> {
    plan(store, &job.share, None, job.whole.1, false)
}

async fn collect(twelvedata: &TwelveData, job: &Job) -> Result<Collected, Trouble> {
    let mut job = job.clone();
    let mut pages = Vec::new();
    for (first, last) in &job.ranges {
        pages.push(twelvedata.daily_prices(&job.share, *first, *last).await?);
    }
    let known = Known::from(&job, &pages);
    let (first, last) = job.whole;
    if job.ranges != [job.whole] && (known.changed || is_given_away(&job, &pages)) {
        job.ranges = vec![job.whole];
        pages = vec![twelvedata.daily_prices(&job.share, first, last).await?];
    }
    // The stored days show a new split. Without any, the prices that were paid
    // have to show it.
    let split = if job.stored.is_empty() {
        let newest = pages.last().map_or(Vec::new(), |pages| days_of(pages));
        twelvedata.last_split(&job.share, &newest).await?
    } else {
        None
    };
    let mut collected = judge(&job, pages, split, SETTLED_AFTER_DAYS)?;
    collected.changed |= known.changed;
    Ok(collected)
}
