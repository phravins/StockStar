use std::collections::HashSet;

use serde::Deserialize;
use stockstar_core::{Instrument, clean_text};

use super::KiteError;

#[derive(Deserialize)]
struct Row {
    instrument_token: u32,
    tradingsymbol: String,
    name: String,
    instrument_type: String,
    segment: String,
    exchange: String,
}

/// Reads Kite's list of NSE instruments and keeps the shares.
pub(super) fn read_shares(csv: &[u8]) -> Result<Vec<Instrument>, KiteError> {
    let bad = |reason: String| KiteError::BadResponse(clean_text(&reason));
    let mut symbols = HashSet::new();
    let mut shares = Vec::new();
    for row in csv::Reader::from_reader(csv).into_deserialize() {
        let row: Row = row.map_err(|e| bad(format!("the instrument list: {e}")))?;
        if (&*row.exchange, &*row.segment, &*row.instrument_type) != ("NSE", "NSE", "EQ") {
            continue;
        }
        if !symbols.insert(row.tradingsymbol.clone()) {
            return Err(bad(format!("{} is listed twice", row.tradingsymbol)));
        }
        shares.push(Instrument {
            symbol: row.tradingsymbol,
            token: row.instrument_token,
            name: clean_text(&row.name),
        });
    }
    if shares.is_empty() {
        return Err(bad("the instrument list has no shares".to_owned()));
    }
    Ok(shares)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The header and the first row are the example in Kite's documentation.
    const LIST: &str = "instrument_token,exchange_token,tradingsymbol,name,last_price,expiry,strike,tick_size,lot_size,instrument_type,segment,exchange
408065,1594,INFY,INFOSYS,0,,,0.05,1,EQ,NSE,NSE
256265,1001,NIFTY 50,NIFTY 50,0,,,0,0,EQ,INDICES,NSE
500001,1002,M&M,\"MAHINDRA, MAHINDRA\",0,,0,0.05,1,EQ,NSE,NSE
";

    #[test]
    fn keeps_shares_only() {
        let shares = read_shares(LIST.as_bytes()).unwrap();
        let symbols: Vec<_> = shares.iter().map(|s| s.symbol.as_str()).collect();
        assert_eq!(symbols, ["INFY", "M&M"]);
        assert_eq!(
            (shares[0].token, shares[0].name.as_str()),
            (408065, "INFOSYS")
        );
    }

    #[test]
    fn refuses_a_list_it_cannot_trust() {
        let twice = format!("{LIST}7,7,INFY,OTHER,0,,,0.05,1,EQ,NSE,NSE\n");
        assert!(read_shares(twice.as_bytes()).is_err());
        assert!(read_shares(b"").is_err());
        assert!(read_shares(b"<html>error</html>").is_err());
        assert!(read_shares(LIST.replace("408065", "x").as_bytes()).is_err());
    }
}
