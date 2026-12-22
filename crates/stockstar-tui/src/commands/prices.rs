use std::{io::Write, sync::Arc};

use anyhow::{Result, bail, ensure};
use jiff::{Timestamp, civil::Date};
use stockstar_sources::upstox::Upstox;
use stockstar_store::Store;

use super::show::{find, write_heading};
use crate::{Outcome, format::group_indian, sync};

pub async fn fetch(
    store: &mut Store,
    upstox: Upstox,
    names: &[String],
    from: Option<Date>,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let last = sync::last_complete_day(now);
    ensure!(
        from.is_none_or(|from| from <= last),
        "--from must be {last} or earlier"
    );
    let mut companies = match names {
        [] => store.companies()?,
        names => names
            .iter()
            .map(|name| find(store, name))
            .collect::<Result<_>>()?,
    };
    ensure!(
        !companies.is_empty(),
        "no companies are stored yet; import a filing first"
    );
    companies.sort_by(|a, b| a.isin.cmp(&b.isin));
    companies.dedup_by(|a, b| a.isin == b.isin);

    let mut jobs = Vec::new();
    for company in &companies {
        match sync::plan(store, company, from, last)? {
            Some(job) => jobs.push(job),
            None => sync::write_state(store, company, out)?,
        }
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
    Ok(Outcome::Good)
}
