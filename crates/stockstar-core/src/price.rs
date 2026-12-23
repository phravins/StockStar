use jiff::{Timestamp, civil::Date};
use rust_decimal::Decimal;

use crate::SourceKind;

/// One trading day of a share, in the currency of its market.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyBar {
    pub day: Date,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    pub volume: u64,
}

impl DailyBar {
    /// Says what is impossible about the prices, if anything is.
    pub fn problem(&self) -> Option<&'static str> {
        if [self.open, self.high, self.low, self.close]
            .iter()
            .any(|p| *p <= Decimal::ZERO)
        {
            return Some("a price is zero or negative");
        }
        let inside = |price| self.low <= price && price <= self.high;
        if !inside(self.open) || !inside(self.close) {
            return Some("the open or close is outside the day's low and high");
        }
        None
    }

    pub fn same_prices(&self, other: &Self) -> bool {
        (self.day, self.open, self.high, self.low, self.close)
            == (other.day, other.open, other.high, other.low, other.close)
    }

    /// Whether `now`, the same day fetched again, is on a different scale, as
    /// after a bonus. Even a bonus of one share for twenty moves past prices by
    /// almost 5%; a corrected close moves by far less than 2%.
    pub fn is_rescaled(&self, now: &Self) -> bool {
        let limit = Decimal::new(2, 2);
        let moved = |ratio: Decimal| (ratio - Decimal::ONE).abs() > limit;
        now.close.checked_div(self.close).is_none_or(moved)
    }
}

/// A day whose prices cannot be right. It is kept with its reason and never
/// used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldBar {
    pub day: Date,
    pub reason: String,
}

/// One response from a price source, and what was read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceFetch {
    pub source: SourceKind,
    /// The first and last day that were asked for.
    pub first_day: Date,
    pub last_day: Date,
    /// SHA-256 of the response, in lower-case hex.
    pub sha256: String,
    pub byte_len: u64,
    pub fetched_at: Timestamp,
    pub bars: Vec<DailyBar>,
    pub held: Vec<HeldBar>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(open: i64, high: i64, low: i64, close: i64) -> DailyBar {
        let day = Date::constant(2025, 4, 1);
        let [open, high, low, close] = [open, high, low, close].map(Decimal::from);
        DailyBar {
            day,
            open,
            high,
            low,
            close,
            volume: 0,
        }
    }

    #[test]
    fn impossible_prices_are_noticed() {
        assert_eq!(bar(10, 12, 9, 11).problem(), None);
        assert_eq!(bar(10, 10, 10, 10).problem(), None);
        for bad in [
            bar(0, 12, 0, 11),
            bar(10, 12, 9, 13),
            bar(8, 12, 9, 11),
            bar(10, 9, 12, 11),
        ] {
            assert!(bad.problem().is_some(), "{bad:?}");
        }
    }

    #[test]
    fn a_new_scale_is_not_a_correction() {
        let stored = bar(1000, 1000, 1000, 1000);
        assert!(!stored.is_rescaled(&bar(1000, 1010, 990, 1010)));
        assert!(stored.is_rescaled(&bar(500, 500, 500, 500)));
        assert!(stored.is_rescaled(&bar(952, 952, 952, 952)));
    }
}
