//! The list of shares that Upstox publishes for each exchange every morning.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

use flate2::read::GzDecoder;
use serde::Deserialize;
use stockstar_core::{Isin, Listing, ShareId, Venue, clean_text};

use super::UpstoxError;
use crate::{http::json_place, sec};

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
    /// The group of a share on BSE.
    #[serde(default)]
    instrument_type: String,
    /// The number of a share on BSE.
    #[serde(default)]
    exchange_token: String,
    /// Which exchange in the United States.
    #[serde(default)]
    foreign_exchange: String,
    #[serde(default)]
    is_etf: bool,
}

fn unpack(packed: &[u8]) -> Result<Vec<Instrument>, UpstoxError> {
    let mut text = Vec::new();
    let mut reader = GzDecoder::new(packed).take(MAX_LIST_BYTES);
    reader
        .read_to_end(&mut text)
        .map_err(|_| bad("the list of shares cannot be unpacked".to_owned()))?;
    serde_json::from_slice(&text)
        .map_err(|e| bad(format!("the list of shares, {}", json_place(&e))))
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

/// The groups of small companies on BSE.
const BSE_SMALL: [&str; 3] = ["M", "MT", "MS"];

/// Reads the lists of NSE and BSE. A list that is far too short is refused, so
/// that a broken answer does not make every company disappear.
pub(super) fn india(nse: &[u8], bse: &[u8], at_least: usize) -> Result<Vec<Listing>, UpstoxError> {
    let mut bse: BTreeMap<Isin, Instrument> = ordinary_shares(unpack(bse)?, "BSE_EQ").collect();
    let on_bse = bse.len();
    let mut shares = Vec::new();
    let mut symbols = BTreeSet::new();
    for (isin, item) in ordinary_shares(unpack(nse)?, "NSE_EQ") {
        let Some((symbol, name)) = symbol_and_name(&item) else {
            continue;
        };
        if !symbols.insert(symbol.clone()) {
            return Err(bad(format!("the symbol {symbol} is listed twice")));
        }
        let there = bse.remove(&isin);
        shares.push(Listing {
            id: isin.into(),
            symbol,
            name,
            venue: match there {
                Some(_) => Venue::NseAndBse,
                None => Venue::Nse,
            },
            small: item.security_type == "SME",
            bse_code: there.and_then(|there| bse_code(&there)),
            cik: None,
        });
    }
    if shares.len() < at_least || on_bse < at_least {
        return Err(bad(format!(
            "the lists hold only {} shares on NSE and {on_bse} on BSE",
            shares.len(),
        )));
    }
    // What is left trades only on BSE.
    for (isin, item) in bse {
        let Some((mut symbol, name)) = symbol_and_name(&item) else {
            continue;
        };
        // A few symbols belong to another company on NSE.
        if !symbols.insert(symbol.clone()) {
            symbol += ".BSE";
            if !symbols.insert(symbol.clone()) {
                return Err(bad(format!("the symbol {symbol} is listed twice")));
            }
        }
        shares.push(Listing {
            id: isin.into(),
            symbol,
            name,
            venue: Venue::Bse,
            small: BSE_SMALL.contains(&item.instrument_type.as_str()),
            bse_code: bse_code(&item),
            cik: None,
        });
    }
    shares.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    Ok(shares)
}

fn symbol_and_name(item: &Instrument) -> Option<(String, String)> {
    let symbol = clean_text(&item.trading_symbol).trim().to_ascii_uppercase();
    // The list of BSE writes "&" as on a web page.
    let name = clean_text(&item.name).replace("&amp;", "&");
    let both = !symbol.is_empty() && !name.trim().is_empty();
    both.then_some((symbol, name))
}

fn bse_code(item: &Instrument) -> Option<String> {
    let code = &item.exchange_token;
    let is_code = code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit());
    is_code.then(|| code.clone())
}

/// Reads the list of the United States and picks the shares of companies, the
/// ones from other countries included.
pub(super) fn united_states(list: &[u8], at_least: usize) -> Result<Vec<Listing>, UpstoxError> {
    let mut shares = BTreeMap::new();
    for item in unpack(list)? {
        if item.segment != "US_EQ" || item.is_etf {
            continue;
        }
        let Some((symbol, name)) = symbol_and_name(&item) else {
            continue;
        };
        let (Ok(id), Some(venue)) = (ShareId::us(&symbol), us_venue(&item.foreign_exchange)) else {
            continue;
        };
        let cik = sec::cik_of(&symbol);
        // The list does not mark every fund as one. The few of them that send
        // their results to the SEC like a company stay.
        if !is_us_share(&symbol, &name) || (cik.is_none() && is_fund(&name)) {
            continue;
        }
        let share = Listing {
            id: id.clone(),
            cik,
            symbol,
            name,
            venue,
            small: false,
            bse_code: None,
        };
        shares.insert(id, share);
    }
    if shares.len() < at_least {
        return Err(bad(format!(
            "the list holds only {} shares in the United States",
            shares.len()
        )));
    }
    Ok(shares.into_values().collect())
}

fn us_venue(code: &str) -> Option<Venue> {
    Some(match code {
        "NASDAQ" => Venue::Nasdaq,
        "NYSE" => Venue::Nyse,
        "AMEX" => Venue::NyseAmerican,
        "ARCA" => Venue::NyseArca,
        "BATS" => Venue::Cboe,
        "TXSE" => Venue::Texas,
        _ => return None,
    })
}

/// Whether this is a share of a company, and not one of the other securities
/// that companies list: warrants, rights, units, preferred shares and notes.
fn is_us_share(symbol: &str, name: &str) -> bool {
    // Only classes of shares, as in BRK.B, have one letter from A to K here.
    if let Some((_, class)) = symbol.split_once('.')
        && !matches!(class.as_bytes(), [b'A'..=b'K'])
    {
        return false;
    }
    let name = name.to_ascii_lowercase();
    let words: BTreeSet<&str> = name.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    let has = |wanted: &[&str]| wanted.iter().any(|word| words.contains(word));
    // Five letters on Nasdaq, of which the last one tells the kind.
    let ends_with = |letter: char| symbol.len() >= 5 && symbol.ends_with(letter);
    let other = has(&["warrant", "warrants", "preferred", "preference", "etn", "etns", "etf"])
        || has(&["debenture", "debentures", "notes", "bonds"])
        || (has(&["right", "rights"]) && ends_with('R'))
        || (has(&["unit", "units"]) && ends_with('U'))
        // A fixed rate of interest.
        || name.contains('%')
        || (has(&["depositary"]) && has(&["interest", "1", "40th", "1000th"]) && !has(&["american"]));
    !other
}

/// Whether the name is that of a fund.
fn is_fund(name: &str) -> bool {
    const WORDS: [&str; 14] = [
        "fund",
        "funds",
        "fd",
        "etf",
        "etfs",
        "adrhedged",
        "municipal",
        "municipals",
        "muni",
        "ishares",
        "proshares",
        "wisdomtree",
        "yieldmax",
        "strats",
    ];
    let name = name.to_ascii_lowercase();
    let mut words = name.split(|c: char| !c.is_ascii_alphanumeric());
    words.any(|word| WORDS.contains(&word))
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
    const BSE: &str = r#"[
        {"segment":"BSE_EQ","isin":"INE002A01018","trading_symbol":"RELIANCE","name":"x","instrument_type":"A","exchange_token":"500325"},
        {"segment":"BSE_EQ","isin":"INE123A01012","trading_symbol":"PERFECT","name":"Perfect Trade &amp; Finance Ltd","instrument_type":"X","exchange_token":"512345"},
        {"segment":"BSE_EQ","isin":"INE456B01022","trading_symbol":"TINY","name":"Tiny Limited","instrument_type":"MT","exchange_token":"544999"},
        {"segment":"BSE_EQ","isin":"IN0020200054","trading_symbol":"GSEC","name":"A GOVERNMENT BOND","instrument_type":"G"}
    ]"#;

    #[test]
    fn keeps_only_ordinary_shares() {
        let shares = india(&pack(NSE), &pack(BSE), 1).unwrap();
        let text: Vec<_> = shares
            .iter()
            .map(|s| (s.symbol.as_str(), s.traded_on(), s.bse_code.as_deref()))
            .collect();
        assert_eq!(
            text,
            [
                ("PERFECT", "NSE Emerge", None),
                // The symbol belongs to another company on NSE.
                ("PERFECT.BSE", "BSE", Some("512345")),
                ("RELIANCE", "NSE and BSE", Some("500325")),
                ("TINY", "BSE SME", Some("544999")),
            ]
        );
        assert_eq!(shares[1].name, "Perfect Trade & Finance Ltd");
        assert_eq!(shares[2].name, "RELIANCE INDUSTRIES LTD");
    }

    #[test]
    fn broken_lists_are_refused() {
        assert!(india(&pack(NSE), &pack(BSE), 1000).is_err());
        assert!(india(b"not packed", &pack(BSE), 0).is_err());
        assert!(india(&pack("[{]"), &pack(BSE), 0).is_err());
        let twice = NSE.replace("PERFECT\",\"name", "RELIANCE\",\"name");
        assert!(india(&pack(&twice), &pack(BSE), 0).is_err());
        assert!(united_states(&pack("[]"), 1).is_err());
    }

    #[test]
    fn keeps_the_shares_of_companies_in_the_united_states() {
        let item = |symbol: &str, name: &str, exchange: &str, fund: bool| {
            format!(
                r#"{{"segment":"US_EQ","trading_symbol":"{symbol}","name":"{name}","foreign_exchange":"{exchange}","is_etf":{fund}}}"#
            )
        };
        let list = [
            item("AAPL", "Apple Inc.", "NASDAQ", false),
            item("BRK.B", "BERKSHIRE HATHAWAY Class B", "NYSE", false),
            item(
                "TM",
                "Toyota Motor Corporation American Depositary Shares (Each representing ten Ordinary Shares)",
                "NYSE",
                false,
            ),
            item("ET", "Energy Transfer LP Common Units", "NYSE", false),
            item("SPY", "An S&P 500 ETF Trust", "ARCA", true),
            item(
                "NPWR.WS",
                "NET Power Inc. Redeemable warrants",
                "NYSE",
                false,
            ),
            item(
                "EDBLW",
                "Edible Garden AG Incorporated Warrant",
                "NASDAQ",
                false,
            ),
            item(
                "WTGUU",
                "Wintergreen Acquisition Corp. Unit",
                "NASDAQ",
                false,
            ),
            item(
                "FSHPR",
                "Flag Ship Acquisition Corp. Right",
                "NASDAQ",
                false,
            ),
            item(
                "CFG.PRI",
                "Citizens Financial Group, Inc. Depositary Shares",
                "NYSE",
                false,
            ),
            item(
                "SREA",
                "Sempra 5.750% Junior Subordinated Notes due 2079",
                "NYSE",
                false,
            ),
            item("BAD'S", "Not a symbol", "NYSE", false),
            item("AGGY", "WisdomTree Yield Enhanced Bond", "NYSE", false),
            item("NEWCO", "A Company That Is New", "NYSE", false),
        ];
        let shares = united_states(&pack(&format!("[{}]", list.join(","))), 1).unwrap();
        let ids: Vec<_> = shares.iter().map(|share| share.id.as_str()).collect();
        assert_eq!(ids, ["US:AAPL", "US:BRK.B", "US:ET", "US:NEWCO", "US:TM"]);
        assert_eq!(shares[0].cik, Some(320_193));
        assert_eq!(shares[0].venue, Venue::Nasdaq);
    }
}
