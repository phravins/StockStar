//! Finds shares on the list of NSE.

use std::io::Write;

use anyhow::{Context, Result, bail};
use jiff::{SignedDuration, Timestamp};
use stockstar_core::Listing;
use stockstar_sources::upstox::Upstox;
use stockstar_store::{CompanySummary, Store};

use super::show::find;
use crate::Outcome;

/// New companies are listed every week.
const OLDEST_LIST: SignedDuration = SignedDuration::from_hours(3 * 24);

/// How many shares a search shows.
const MOST_FOUND: usize = 30;

/// Downloads the list of shares when there is none or it is old. An old list is
/// better than none, so a failure is then only mentioned.
pub async fn refresh(
    store: &mut Store,
    upstox: &Upstox,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<()> {
    let stored = store.listings_date()?;
    if stored.is_some_and(|date| now.duration_since(date) < OLDEST_LIST) {
        return Ok(());
    }
    match (upstox.shares().await, stored) {
        (Ok(shares), _) => store.save_listings(&shares, now)?,
        (Err(error), None) => return Err(error).context("cannot fetch the list of shares"),
        (Err(error), Some(date)) => writeln!(
            out,
            "note: the list of shares is from {}, because {error}",
            date.strftime("%Y-%m-%d")
        )?,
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
        writeln!(out, "No share on NSE matches \"{text}\"")?;
        return Ok(Outcome::Problems);
    }
    writeln!(out, "{:<14}{:<14}{:<16}Name", "Symbol", "ISIN", "Traded on")?;
    for share in found.iter().take(MOST_FOUND) {
        let market = match (share.small, share.on_bse) {
            (true, _) => "NSE Emerge",
            (false, true) => "NSE and BSE",
            (false, false) => "NSE",
        };
        writeln!(
            out,
            "{:<14}{:<14}{market:<16}{}",
            share.symbol, share.isin, share.name
        )?;
    }
    if found.len() > MOST_FOUND {
        writeln!(out, "There are more; add a word to the search")?;
    }
    Ok(Outcome::Good)
}

/// Finds a share by its symbol or ISIN among the stored companies and on the
/// list.
pub fn resolve(store: &Store, name: &str) -> Result<Listing> {
    if !store.find_companies(name)?.is_empty() {
        return listing_of(store, &find(store, name)?);
    }
    match store.listing(name)? {
        Some(share) => Ok(share),
        None => {
            let similar = store.search_listings(name, 5)?;
            let similar: Vec<_> = similar
                .iter()
                .map(|s| format!("{} ({})", s.symbol, s.name))
                .collect();
            if similar.is_empty() {
                bail!("no share on NSE has the symbol or ISIN {name}; try `stockstar search`");
            }
            bail!(
                "no share on NSE has the symbol {name}; did you mean {}?",
                similar.join(", ")
            )
        }
    }
}

/// The entry of a stored company, which may have left the list.
pub fn listing_of(store: &Store, company: &CompanySummary) -> Result<Listing> {
    let isin = &company.isin;
    let listed = store.listing(isin.as_str())?;
    Ok(listed.unwrap_or_else(|| Listing {
        isin: isin.clone(),
        symbol: company.symbol.clone().unwrap_or_else(|| isin.to_string()),
        name: company.name.clone(),
        small: false,
        on_bse: true,
    }))
}
