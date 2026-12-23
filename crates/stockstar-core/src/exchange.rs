use jiff::{Timestamp, civil::Date};
use rust_decimal::Decimal;

use crate::Currency;

/// What one euro cost on a day, as the European Central Bank published it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EuroRate {
    pub currency: Currency,
    pub per_euro: Decimal,
    pub day: Date,
}

/// The rates of one day, and where they came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateFetch {
    pub rates: Vec<EuroRate>,
    /// SHA-256 of the response, in lower-case hex.
    pub sha256: String,
    pub fetched_at: Timestamp,
}

/// What one dollar cost in another currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DollarRate {
    pub currency: Currency,
    pub per_dollar: Decimal,
    pub day: Date,
}

impl DollarRate {
    /// Works the rate out from two rates of one day.
    pub fn from_euro(other: &EuroRate, dollar: &EuroRate) -> Option<Self> {
        let fits = dollar.currency == Currency::USD && dollar.day == other.day;
        let per_dollar = other.per_euro.checked_div(dollar.per_euro)?;
        (fits && per_dollar > Decimal::ZERO).then_some(Self {
            currency: other.currency,
            per_dollar,
            day: other.day,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dollar_is_worked_out_from_two_rates_of_one_day() {
        let rate = |code: &str, per_euro: &str, day: &str| EuroRate {
            currency: code.parse().unwrap(),
            per_euro: per_euro.parse().unwrap(),
            day: day.parse().unwrap(),
        };
        let dollar = rate("USD", "1.25", "2026-12-23");
        let yen = DollarRate::from_euro(&rate("JPY", "200", "2026-12-23"), &dollar).unwrap();
        assert_eq!(yen.per_dollar, Decimal::from(160));
        assert_eq!(yen.currency.as_str(), "JPY");
        let earlier = rate("JPY", "200", "2026-12-22");
        assert_eq!(DollarRate::from_euro(&earlier, &dollar), None);
        assert_eq!(DollarRate::from_euro(&dollar, &earlier), None);
    }
}
