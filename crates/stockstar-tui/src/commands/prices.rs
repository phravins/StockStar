use std::{io::Write, sync::Arc};

use anyhow::{Result, bail, ensure};
use jiff::{Timestamp, civil::Date};
use stockstar_sources::kite::{Kite, KiteError};
use stockstar_store::Store;

use super::show::{find, write_heading};
use crate::{
    Outcome,
    format::group_indian,
    sync::{self, Plan},
    vault::{SecretStore, Vault},
};

pub async fn fetch<S: SecretStore>(
    store: &mut Store,
    vault: &Vault<S>,
    kite: Kite,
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
    let mut without_symbol = false;
    for company in &companies {
        let name = company.symbol.as_deref().unwrap_or(&company.name);
        match sync::plan(store, company, from, last)? {
            Plan::UpToDate(day) => writeln!(out, "{name}: up to date, asked for up to {day}")?,
            Plan::Fetch(job) => jobs.push(job),
            Plan::NoSymbol => {
                without_symbol = true;
                writeln!(
                    out,
                    "{name}: no symbol is stored, so its prices cannot be found"
                )?;
            }
        }
    }
    let mut outcome = Outcome::Good;
    if !jobs.is_empty() {
        // Looked up only now: with nothing to fetch, no login is needed.
        let session = match vault.session()? {
            None => bail!("you are not logged in to Kite; run `stockstar login`"),
            Some(session) if session.has_ended(now) => bail!(KiteError::SessionEnded),
            Some(session) => session,
        };
        outcome = sync::run(store, Arc::new(kite), Arc::new(session), jobs, now, out).await?;
    }
    Ok(if without_symbol {
        Outcome::Problems
    } else {
        outcome
    })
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
        "{} days of prices for {}, asked for from {} to {}",
        history.days, history.symbol, history.asked_from, history.asked_to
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
