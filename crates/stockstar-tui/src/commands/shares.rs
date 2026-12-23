//! Finds shares on the lists of the exchanges.

use std::io::Write;

use anyhow::{Result, bail};
use jiff::{SignedDuration, Timestamp};
use stockstar_core::{Listing, Market, SourceKind, Venue};
use stockstar_sources::{sec, upstox::Upstox};
use stockstar_store::{CompanySummary, Store};

use super::show::find;
use crate::Outcome;

/// New companies are listed every week.
const OLDEST_LIST: SignedDuration = SignedDuration::from_hours(3 * 24);

/// How many shares a search shows.
const MOST_FOUND: usize = 30;

const MARKETS: [(Market, &str); 2] = [
    (Market::India, "India"),
    (Market::UnitedStates, "the United States"),
];

/// Downloads the lists of shares that are not there or are old. An old list is
/// better than none, so a failure is then only mentioned, and one country does
/// not stand in the way of the other.
pub async fn refresh(
    store: &mut Store,
    upstox: &Upstox,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<()> {
    let mut failures = Vec::new();
    for (market, country) in MARKETS {
        let stored = store.listings_date(market)?;
        if stored.is_some_and(|date| now.duration_since(date) < OLDEST_LIST) {
            continue;
        }
        let fetched = match market {
            Market::India => upstox.shares().await,
            Market::UnitedStates => upstox.us_shares().await,
        };
        match (fetched, stored) {
            (Ok(shares), _) => store.save_listings(market, &shares, now)?,
            (Err(error), None) => {
                failures.push(format!(
                    "cannot fetch the list of shares in {country}: {error}"
                ));
            }
            (Err(error), Some(date)) => writeln!(
                out,
                "note: the list of shares in {country} is from {}, because {error}",
                date.strftime("%Y-%m-%d")
            )?,
        }
    }
    if failures.len() == MARKETS.len() {
        bail!("{}", failures.join("; "));
    }
    for failure in failures {
        writeln!(out, "note: {failure}")?;
    }
    Ok(())
}

pub async fn search(
    store: &mut Store,
    upstox: &Upstox,
    text: &str,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    refresh(store, upstox, now, out).await?;
    let found = store.search_listings(text, MOST_FOUND + 1)?;
    if found.is_empty() {
        writeln!(
            out,
            "No share in India or the United States matches \"{text}\""
        )?;
        return Ok(Outcome::Problems);
    }
    writeln!(out, "{:<14}{:<14}{:<16}Name", "Symbol", "ID", "Traded on")?;
    for share in found.iter().take(MOST_FOUND) {
        writeln!(
            out,
            "{:<14}{:<14}{:<16}{}",
            share.symbol,
            share.id,
            share.traded_on(),
            share.name
        )?;
    }
    if found.len() > MOST_FOUND {
        writeln!(out, "There are more; add a word to the search")?;
    }
    Ok(Outcome::Good)
}

/// Finds a share by its symbol, ISIN or BSE number, or by `US:` and its symbol,
/// on the lists and among the stored companies. A symbol that is used in both
/// countries stands for the share in India.
pub fn resolve(store: &Store, name: &str) -> Result<Listing> {
    let listed = store.listing(name)?;
    let is_in_india = |share: &Listing| share.id.market() == Market::India;
    if let Some(share) = listed.as_ref().filter(|share| is_in_india(share)) {
        return Ok(share.clone());
    }
    if !store.find_companies(name)?.is_empty() {
        return listing_of(store, &find(store, name)?);
    }
    if let Some(share) = listed {
        return Ok(share);
    }
    let similar = store.search_listings(name, 5)?;
    let similar: Vec<_> = similar
        .iter()
        .map(|s| match s.id.market() {
            Market::India => format!("{} ({})", s.symbol, s.name),
            Market::UnitedStates => format!("{} ({})", s.id, s.name),
        })
        .collect();
    if similar.is_empty() {
        bail!("no share has the symbol or ISIN {name}; try `stockstar search`");
    }
    bail!(
        "no share has the symbol {name}; did you mean {}?",
        similar.join(", ")
    )
}

/// Puts the companies that were asked for on the watchlist, if they are stored
/// now.
pub fn watch(store: &mut Store, names: &[String]) -> Result<()> {
    for name in names {
        if let Ok(share) = resolve(store, name) {
            store.watch(&share.id)?;
        }
    }
    Ok(())
}

/// The entry of a stored company, which may have left the list.
pub fn listing_of(store: &Store, company: &CompanySummary) -> Result<Listing> {
    let id = &company.share;
    if let Some(listed) = store.listing(id.as_str())? {
        return Ok(listed);
    }
    let symbol = company.symbol.clone();
    let symbol = symbol.unwrap_or_else(|| id.us_symbol().unwrap_or(id.as_str()).to_owned());
    let source = store.price_history(id)?.and_then(|history| history.source);
    let venue = match (id.market(), source) {
        (Market::UnitedStates, _) => Venue::Nasdaq,
        (Market::India, Some(SourceKind::UpstoxBse)) => Venue::Bse,
        (Market::India, _) => Venue::NseAndBse,
    };
    Ok(Listing {
        id: id.clone(),
        cik: id.us_symbol().and_then(sec::cik_of),
        symbol,
        name: company.name.clone(),
        venue,
        small: false,
        bse_code: None,
    })
}
