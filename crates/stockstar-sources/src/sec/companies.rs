use std::{collections::HashMap, sync::OnceLock};

/// Symbols with the number of the company behind them at the SEC, taken from
/// the submissions data of the SEC. The program asks the SEC again whether the
/// company still has the symbol before it uses any results.
const COMPANIES: &str = include_str!("../../data/sec_companies.csv");

/// The number of a company at the SEC (its CIK), found by the symbol of its
/// share.
pub fn cik_of(symbol: &str) -> Option<u32> {
    static NUMBERS: OnceLock<HashMap<&str, u32>> = OnceLock::new();
    let numbers = NUMBERS.get_or_init(|| {
        let lines = COMPANIES.lines().filter_map(|line| line.split_once(','));
        lines
            .filter_map(|(symbol, cik)| Some((symbol, cik.parse().ok()?)))
            .collect()
    });
    numbers.get(symbol).copied()
}

#[cfg(test)]
mod tests {
    use stockstar_core::ShareId;

    use super::*;

    #[test]
    fn knows_large_companies() {
        assert_eq!(cik_of("AAPL"), Some(320_193));
        assert_eq!(cik_of("BRK.B"), Some(1_067_983));
        assert_eq!(cik_of("INFY"), Some(1_067_491));
        assert_eq!(cik_of("symbol"), None);
    }

    #[test]
    fn every_line_can_be_used() {
        let mut lines = COMPANIES.lines();
        assert_eq!(lines.next(), Some("symbol,cik"));
        let mut last = "";
        for line in lines {
            let (symbol, cik) = line.split_once(',').unwrap();
            assert!(ShareId::us(symbol).is_ok(), "{line}");
            assert!(cik.parse::<u32>().is_ok(), "{line}");
            assert!(last < symbol, "{last} and {symbol} are not in order");
            last = symbol;
        }
    }
}
