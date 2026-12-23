//! The list of shares that Upstox publishes for each exchange every morning.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

use flate2::read::GzDecoder;
use serde::Deserialize;
use stockstar_core::{Isin, Listing, clean_text};

use super::UpstoxError;

/// Many times larger than the unpacked list.
const MAX_LIST_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Deserialize)]
struct Instrument {
    segment: String,
    #[serde(default)]
    isin: String,
    #[serde(default)]
    trading_symbol: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    security_type: String,
}

fn unpack(packed: &[u8]) -> Result<Vec<Instrument>, UpstoxError> {
    let mut text = Vec::new();
    let mut reader = GzDecoder::new(packed).take(MAX_LIST_BYTES);
    reader
        .read_to_end(&mut text)
        .map_err(|_| bad("the list of shares cannot be unpacked".to_owned()))?;
    serde_json::from_slice(&text).map_err(|e| {
        let (line, column, kind) = (e.line(), e.column(), e.classify());
        bad(format!(
            "the list of shares, line {line}, column {column}: {kind:?}"
        ))
    })
}

/// Picks the ordinary shares of companies. Their ISIN starts with INE, and its
/// eighth and ninth characters are 01; bonds, funds and rights have others.
fn ordinary_shares(
    instruments: Vec<Instrument>,
    segment: &str,
) -> impl Iterator<Item = (Isin, Instrument)> {
    instruments
        .into_iter()
        .filter(move |item| item.segment == segment)
        .filter_map(|item| {
            let isin: Isin = item.isin.parse().ok()?;
            let is_share = isin.as_str().starts_with("INE") && &isin.as_str()[7..9] == "01";
            is_share.then_some((isin, item))
        })
}

/// Reads the two lists. A list that is far too short is refused, so that a
/// broken answer does not make every company disappear.
pub(super) fn read(nse: &[u8], bse: &[u8], at_least: usize) -> Result<Vec<Listing>, UpstoxError> {
    let bse: BTreeSet<Isin> = ordinary_shares(unpack(bse)?, "BSE_EQ")
        .map(|(isin, _)| isin)
        .collect();
    let mut shares = BTreeMap::new();
    let mut symbols = BTreeSet::new();
    for (isin, item) in ordinary_shares(unpack(nse)?, "NSE_EQ") {
        let symbol = clean_text(&item.trading_symbol).to_ascii_uppercase();
        if symbol.is_empty() || item.name.trim().is_empty() {
            continue;
        }
        if !symbols.insert(symbol.clone()) {
            return Err(bad(format!("the symbol {symbol} is listed twice")));
        }
        let share = Listing {
            symbol,
            name: clean_text(&item.name),
            small: item.security_type == "SME",
            on_bse: bse.contains(&isin),
            isin: isin.clone(),
        };
        shares.insert(isin, share);
    }
    if shares.len() < at_least || bse.len() < at_least {
        return Err(bad(format!(
            "the lists hold only {} shares on NSE and {} on BSE",
            shares.len(),
            bse.len()
        )));
    }
    Ok(shares.into_values().collect())
}

fn bad(reason: String) -> UpstoxError {
    UpstoxError::BadResponse(reason)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::{Compression, write::GzEncoder};

    use super::*;

    fn pack(text: &str) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(text.as_bytes()).unwrap();
        encoder.finish().unwrap()
    }

    const NSE: &str = r#"[
        {"segment":"NSE_EQ","isin":"INE002A01018","trading_symbol":"RELIANCE","name":"RELIANCE INDUSTRIES LTD","security_type":"NORMAL"},
        {"segment":"NSE_EQ","isin":"INE925S01012","trading_symbol":"PERFECT","name":"PERFECT INFRAENGINEER LTD","security_type":"SME"},
        {"segment":"NSE_EQ","isin":"INE002A08534","trading_symbol":"RIL-BOND","name":"A BOND"},
        {"segment":"NSE_EQ","isin":"INF204KB14I2","trading_symbol":"NIFTYBEES","name":"A FUND"},
        {"segment":"NSE_FO","trading_symbol":"RELIANCE FUT","name":"A FUTURE"}
    ]"#;
    const BSE: &str =
        r#"[{"segment":"BSE_EQ","isin":"INE002A01018","trading_symbol":"RELIANCE","name":"x"}]"#;

    #[test]
    fn keeps_only_ordinary_shares() {
        let shares = read(&pack(NSE), &pack(BSE), 1).unwrap();
        let text: Vec<_> = shares
            .iter()
            .map(|s| (s.symbol.as_str(), s.small, s.on_bse))
            .collect();
        assert_eq!(text, [("RELIANCE", false, true), ("PERFECT", true, false)]);
        assert_eq!(shares[0].name, "RELIANCE INDUSTRIES LTD");
    }

    #[test]
    fn broken_lists_are_refused() {
        assert!(read(&pack(NSE), &pack(BSE), 1000).is_err());
        assert!(read(b"not packed", &pack(BSE), 0).is_err());
        assert!(read(&pack("[{]"), &pack(BSE), 0).is_err());
        let twice = NSE.replace("PERFECT\",\"name", "RELIANCE\",\"name");
        assert!(read(&pack(&twice), &pack(BSE), 0).is_err());
    }
}
