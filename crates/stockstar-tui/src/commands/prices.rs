use std::{io::Write, sync::Arc};

use anyhow::{Result, bail, ensure};
use jiff::{Timestamp, civil::Date};
use stockstar_core::{Listing, Market, SourceKind};
use stockstar_sources::{dolthub::DoltHub, ecb::Ecb, sec::Sec, upstox::Upstox};
use stockstar_store::Store;

use super::{
    results,
    shares::{listing_of, refresh, resolve},
    show::{find, write_heading},
};
use crate::{
    Outcome,
    format::price,
    sync::{self, Desks},
};

/// All services that data comes from.
pub struct Sources {
    pub upstox: Upstox,
    pub dolthub: DoltHub,
    pub sec: Sec,
    pub ecb: Ecb,
}

impl Sources {
    pub fn new() -> Result<Self> {
        Ok(Self {
            upstox: Upstox::new()?,
            dolthub: DoltHub::new()?,
            sec: Sec::new()?,
            ecb: Ecb::new()?,
        })
    }
}

pub async fn fetch(
    store: &mut Store,
    sources: Sources,
    names: &[String],
    all: bool,
    from: Option<Date>,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let last = sync::last_complete_day(Market::UnitedStates, now);
    ensure!(
        from.is_none_or(|from| from <= last),
        "--from must be {last} or earlier"
    );
    refresh(store, &sources.upstox, now, out).await?;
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
        shares.extend(store.listings(Market::India)?);
    }
    ensure!(
        !shares.is_empty(),
        "name one or more shares, for example `stockstar fetch TCS AAPL`, or use --all"
    );
    shares.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    shares.dedup_by(|a, b| a.id == b.id);
    let mut filed = results::from_sec(store, &sources.sec, &shares, out).await?;
    if results::need_rates(store, &shares)? {
        let rates = results::fetch_rates(store, &sources.ecb, out).await?;
        filed = if filed == Outcome::Good { rates } else { filed };
    }

    let mut jobs = Vec::new();
    let mut complete = 0;
    for share in &shares {
        let last = sync::last_complete_day(share.id.market(), now);
        match sync::plan(store, share, from, last)? {
            Some(job) => jobs.push(job),
            None if all => complete += 1,
            None => sync::write_state(store, share, out)?,
        }
    }
    if complete > 0 {
        writeln!(out, "{complete} shares are already up to date")?;
    }
    let desks = Desks {
        upstox: Arc::new(sources.upstox),
        dolthub: sources.dolthub,
    };
    let fetched = sync::run(store, desks, jobs, out).await?;
    Ok(if filed == Outcome::Good {
        fetched
    } else {
        filed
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
    let market = company.share.market();
    let Some(history) = store.price_history(&company.share)? else {
        bail!(
            "no prices are stored for {}; run `stockstar fetch`",
            company.name
        );
    };
    write_heading(&company, out)?;
    writeln!(
        out,
        "{} days of prices in {}, asked for from {} to {}",
        history.days,
        market.currency(),
        history.asked_from,
        history.asked_to
    )?;
    let open = format!(
        "the market was open on {} more days without a price here",
        history.missing_days
    );
    match history.source {
        Some(SourceKind::DoltHub) => writeln!(
            out,
            "Not compared with a second source, as there is no other open one"
        )?,
        Some(SourceKind::UpstoxBse) => {
            writeln!(
                out,
                "Prices of BSE, the only exchange with this share; {open}"
            )?;
        }
        _ => writeln!(out, "{} compared with BSE; {open}", history.compared_days)?,
    }
    sync::write_jump(store, &company.share, out)?;
    if sync::is_stale(market, &history, now) {
        writeln!(
            out,
            "STALE: later days have not been fetched; run `stockstar fetch`"
        )?;
    }
    let bars = store.latest_prices(&company.share, days)?;
    let has_bse = bars.iter().any(|stored| stored.other_close.is_some());
    let bse = |text: &str| match has_bse {
        true => format!("{text:>14}"),
        false => String::new(),
    };
    writeln!(
        out,
        "\n{:<12}{:>12}{:>12}{:>12}{:>12}{}{:>16}  Source",
        "Day",
        "Open",
        "High",
        "Low",
        "Close",
        bse("Close on BSE"),
        "Volume"
    )?;
    for stored in &bars {
        let bar = &stored.bar;
        let on_bse = stored.other_close;
        let on_bse = on_bse.map_or("-".to_owned(), |close| price(close, market));
        writeln!(
            out,
            "{:<12}{:>12}{:>12}{:>12}{:>12}{}{:>16}  {}, fetched {}",
            bar.day.to_string(),
            price(bar.open, market),
            price(bar.high, market),
            price(bar.low, market),
            price(bar.close, market),
            bse(&on_bse),
            market.digits().group(bar.volume.into(), 0),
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
