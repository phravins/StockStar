use std::{io::Write, sync::Arc};

use anyhow::{Result, bail, ensure};
use jiff::{Timestamp, civil::Date};
use stockstar_core::Listing;
use stockstar_sources::upstox::Upstox;
use stockstar_store::Store;

use super::{
    shares::{listing_of, refresh, resolve},
    show::{find, write_heading},
};
use crate::{Outcome, format::group_indian, sync};

pub async fn fetch(
    store: &mut Store,
    upstox: Upstox,
    names: &[String],
    all: bool,
    from: Option<Date>,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let last = sync::last_complete_day(now);
    ensure!(
        from.is_none_or(|from| from <= last),
        "--from must be {last} or earlier"
    );
    refresh(store, &upstox, now, out).await?;
    let mut shares: Vec<Listing> = names
        .iter()
        .map(|name| resolve(store, name))
        .collect::<Result<_>>()?;
    if names.is_empty() {
        for company in store.companies()? {
            shares.push(listing_of(store, &company)?);
        }
    }
    if all {
        shares.extend(store.listings()?);
    }
    ensure!(
        !shares.is_empty(),
        "name one or more shares, for example `stockstar fetch TCS INFY`, or use --all"
    );
    shares.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    shares.dedup_by(|a, b| a.isin == b.isin);

    let mut jobs = Vec::new();
    let mut complete = 0;
    for share in &shares {
        match sync::plan(store, share, from, last)? {
            Some(job) => jobs.push(job),
            None if all => complete += 1,
            None => sync::write_state(store, share, out)?,
        }
    }
    if complete > 0 {
        writeln!(out, "{complete} shares are already up to date to {last}")?;
    }
    sync::run(store, Arc::new(upstox), jobs, out).await
}

pub fn show(
    store: &Store,
    company: &str,
    days: u32,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let company = find(store, company)?;
    let Some(history) = store.price_history(&company.isin)? else {
        bail!(
            "no prices are stored for {}; run `stockstar fetch`",
            company.name
        );
    };
    write_heading(&company, out)?;
    writeln!(
        out,
        "{} days of prices, asked for from {} to {}",
        history.days, history.asked_from, history.asked_to
    )?;
    writeln!(
        out,
        "{} compared with BSE; the market was open on {} more days without a price here",
        history.compared_days, history.missing_days
    )?;
    sync::write_jump(store, &company.isin, out)?;
    if history.asked_to < sync::last_complete_day(now) {
        writeln!(
            out,
            "STALE: later days have not been fetched; run `stockstar fetch`"
        )?;
    }
    writeln!(
        out,
        "\n{:<12}{:>12}{:>12}{:>12}{:>12}{:>14}  Source",
        "Day", "Open", "High", "Low", "Close", "Volume"
    )?;
    for stored in store.latest_prices(&company.isin, days)? {
        let bar = &stored.bar;
        writeln!(
            out,
            "{:<12}{:>12}{:>12}{:>12}{:>12}{:>14}  {}, fetched {}",
            bar.day.to_string(),
            group_indian(bar.open),
            group_indian(bar.high),
            group_indian(bar.low),
            group_indian(bar.close),
            bar.volume,
            stored.source,
            stored.fetched_at.strftime("%Y-%m-%d")
        )?;
    }
    for held in &history.held {
        writeln!(out, "{} held back: {}", held.day, held.reason)?;
    }
    for far in &history.disputed {
        writeln!(
            out,
            "{} far from BSE: {} here and {} there",
            far.day, far.close, far.other_close
        )?;
    }
    Ok(Outcome::Good)
}
