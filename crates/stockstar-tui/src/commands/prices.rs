use std::{io::Write, sync::Arc};

use anyhow::{Result, bail, ensure};
use jiff::{Timestamp, civil::Date};
use stockstar_core::{Listing, Market, SourceKind};
use stockstar_sources::{
    dolthub::DoltHub,
    ecb::Ecb,
    fincrux::Fincrux,
    key::{Key, Service},
    sec::Sec,
    twelvedata::TwelveData,
    upstox::Upstox,
};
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
    /// These two need a key of the user.
    pub twelvedata: Option<TwelveData>,
    pub fincrux: Option<Fincrux>,
    pub dolthub: DoltHub,
    pub sec: Sec,
    pub ecb: Ecb,
}

impl Sources {
    pub fn new() -> Result<Self> {
        let key = Key::of_user;
        Ok(Self {
            upstox: Upstox::new()?,
            twelvedata: key(Service::TwelveData).map(TwelveData::new).transpose()?,
            fincrux: key(Service::Fincrux)
                .filter(|_| results::USES_FINCRUX)
                .map(Fincrux::new)
                .transpose()?,
            dolthub: DoltHub::new()?,
            sec: Sec::new()?,
            ecb: Ecb::new()?,
        })
    }
}

/// Brings the results and the prices of these shares up to date.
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
    ensure!(
        all || !shares.is_empty(),
        "name one or more shares, for example `stockstar fetch TCS AAPL`, or use --all"
    );
    in_order(&mut shares);
    // The few requests for results in India are not for shares that nobody
    // named.
    let filed = results::fetch(store, &sources, &shares, now, out).await?;
    if all {
        shares.extend(store.listings(Market::India)?);
        in_order(&mut shares);
    }
    let fetched = fetch_prices(store, sources, &shares, all, from, now, out).await?;
    Ok(if filed == Outcome::Good {
        fetched
    } else {
        filed
    })
}

fn in_order(shares: &mut Vec<Listing>) {
    shares.sort_by(|a, b| (&a.symbol, &a.id).cmp(&(&b.symbol, &b.id)));
    shares.dedup_by(|a, b| a.id == b.id);
}

/// Fetches the prices of the days that are missing.
pub async fn fetch_prices(
    store: &mut Store,
    sources: Sources,
    shares: &[Listing],
    all: bool,
    from: Option<Date>,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    let with_key = sources.twelvedata.is_some();
    let mut jobs = Vec::new();
    let mut complete = 0;
    for share in shares {
        let last = sync::last_complete_day(share.id.market(), now);
        match sync::plan(store, share, from, last, with_key)? {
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
        twelvedata: sources.twelvedata,
        dolthub: sources.dolthub,
    };
    sync::run(store, desks, jobs, out).await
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
            "Not compared with a second source; a free key for Twelve Data makes that possible"
        )?,
        Some(SourceKind::TwelveData) if history.compared_days == 0 => writeln!(
            out,
            "Not compared with DoltHub yet; the dashboard does that in the background"
        )?,
        Some(SourceKind::TwelveData) => {
            writeln!(out, "{} compared with DoltHub", history.compared_days)?
        }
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
    let has_other = bars.iter().any(|stored| stored.other_close.is_some());
    let second = match market {
        Market::India => "BSE",
        Market::UnitedStates => "DoltHub",
    };
    let other = |text: &str| match has_other {
        true => format!("{text:>18}"),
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
        other(&format!("Close on {second}")),
        "Volume"
    )?;
    for stored in &bars {
        let bar = &stored.bar;
        let second = stored.other_close;
        let second = second.map_or("-".to_owned(), |close| price(close, market));
        writeln!(
            out,
            "{:<12}{:>12}{:>12}{:>12}{:>12}{}{:>16}  {}, fetched {}",
            bar.day.to_string(),
            price(bar.open, market),
            price(bar.high, market),
            price(bar.low, market),
            price(bar.close, market),
            other(&second),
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
            "{} far from {second}: {} here and {} there",
            far.day, far.close, far.other_close
        )?;
    }
    Ok(Outcome::Good)
}
