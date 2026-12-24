//! The second opinion on the prices of Twelve Data: the closes of the last year
//! are compared with those on DoltHub. That takes about a minute for up to ten
//! shares, so it is done after the prices are there.

use stockstar_sources::dolthub::MOST_SYMBOLS;

use super::*;

/// How often the later days are compared.
const EVERY_DAYS: i32 = 7;

/// The days whose closes are to be compared now, if there are any.
fn range(store: &Store, share: &ShareId) -> Result<Option<Range>> {
    let Some(history) = store.price_history(share)? else {
        return Ok(None);
    };
    let last = match (history.source, history.last) {
        (Some(SourceKind::TwelveData), Some(last)) => last.day,
        _ => return Ok(None),
    };
    let first = match store.compared_to(share)? {
        Some(done) if done.saturating_add(EVERY_DAYS.days()) > last => return Ok(None),
        Some(done) => done.tomorrow()?,
        None => last.saturating_sub(1.year()).tomorrow()?,
    };
    Ok(Some((first, last)))
}

/// Whether the prices of a share wait for their second opinion.
pub fn is_due(store: &Store, share: &ShareId) -> Result<bool> {
    Ok(range(store, share)?.is_some())
}

/// Compares the closes of these shares with those on DoltHub, and stores what
/// it says. The prices stay as they are, and days that differ are named.
pub async fn compare(
    store: &mut Store,
    dolthub: &DoltHub,
    shares: &[Listing],
    out: &mut impl Write,
) -> Result<Outcome> {
    let mut waiting: BTreeMap<Range, Vec<&Listing>> = BTreeMap::new();
    for share in shares {
        if let Some(range) = range(store, &share.id)? {
            waiting.entry(range).or_default().push(share);
        }
    }
    for ((first, last), shares) in waiting {
        for group in shares.chunks(MOST_SYMBOLS) {
            let ids: Vec<ShareId> = group.iter().map(|share| share.id.clone()).collect();
            let known = BTreeMap::new();
            let found = dolthub.daily_prices(&ids, first, last, &known).await;
            let mut found = match found {
                Ok(found) => found,
                Err(error) => {
                    // The prices are there without it, so this is no problem.
                    writeln!(out, "not compared with a second source yet: {error}")?;
                    return Ok(Outcome::Good);
                }
            };
            for share in group {
                let there = found.pages.remove(&share.id).unwrap_or_default();
                judge(store, share, (found.since, last), &days_of(&there), out)?;
            }
            out.flush()?;
        }
    }
    Ok(Outcome::Good)
}

fn judge(
    store: &mut Store,
    share: &Listing,
    (first, last): Range,
    there: &[DailyBar],
    out: &mut impl Write,
) -> Result<()> {
    let mut here = store.prices_since(&share.id, first)?;
    here.retain(|bar| bar.day <= last);
    // Leaves out the days on which only the other source is on a wrong scale.
    let closes: BTreeMap<Date, Decimal> = stockstar_core::compare(&here, there)
        .days
        .into_iter()
        .collect();
    if closes.is_empty() {
        writeln!(out, "{}: DoltHub has no prices to compare", share.symbol)?;
        return Ok(());
    }
    let differs = |bar: &&DailyBar| {
        let other = closes.get(&bar.day).copied().unwrap_or(bar.close);
        let gap = (bar.close - other).abs();
        gap > other / Decimal::ONE_HUNDRED && gap > Decimal::new(2, 2)
    };
    let far = here.iter().filter(differs).map(|bar| Disputed {
        day: bar.day,
        close: bar.close,
        other_close: closes[&bar.day],
    });
    let far: Vec<Disputed> = far.collect();
    store.save_comparison(&share.id, (first, last), &closes, &far)?;
    write!(
        out,
        "{}: {} compared with DoltHub",
        share.symbol,
        days(closes.len())
    )?;
    match far.first() {
        None => writeln!(out, ", none differs by more than 1%")?,
        Some(first) => writeln!(
            out,
            ", {} by more than 1%, from {}: {} here and {} there",
            match far.len() {
                1 => "1 differs".to_owned(),
                count => format!("{count} differ"),
            },
            first.day,
            first.close,
            first.other_close
        )?,
    }
    Ok(())
}
