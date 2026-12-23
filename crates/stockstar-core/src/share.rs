use std::{fmt, str::FromStr};

use thiserror::Error;

use crate::{Currency, Digits, Isin, IsinError};

/// Written before the symbol of a share that is listed in the United States.
const US: &str = "US:";

/// The longest symbols in the United States, such as `BRK.B`, are far shorter.
const LONGEST_SYMBOL: usize = 10;

/// A country whose shares StockStar knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Market {
    India,
    UnitedStates,
}

impl Market {
    /// The currency of all share prices there.
    pub const fn currency(self) -> Currency {
        match self {
            Self::India => Currency::INR,
            Self::UnitedStates => Currency::USD,
        }
    }

    /// How people there write large numbers.
    pub const fn digits(self) -> Digits {
        match self {
            Self::India => Digits::Indian,
            Self::UnitedStates => Digits::Thousands,
        }
    }
}

/// What identifies a share in StockStar: its ISIN in India, and `US:` with its
/// symbol in the United States, where no open source gives the ISIN.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShareId(String);

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ShareIdError {
    #[error("write a share in the United States as US:SYMBOL, for example US:AAPL")]
    Symbol,
    #[error(transparent)]
    Isin(#[from] IsinError),
}

impl ShareId {
    pub fn us(symbol: &str) -> Result<Self, ShareIdError> {
        format!("{US}{symbol}").parse()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn market(&self) -> Market {
        match self.us_symbol() {
            Some(_) => Market::UnitedStates,
            None => Market::India,
        }
    }

    /// The symbol, if the share is listed in the United States.
    pub fn us_symbol(&self) -> Option<&str> {
        self.0.strip_prefix(US)
    }

    /// What to type for this share in a command. A symbol alone means the share in
    /// India if both countries use it.
    pub fn typed<'a>(&'a self, symbol: &'a str) -> &'a str {
        match self.market() {
            Market::India => symbol,
            Market::UnitedStates => self.as_str(),
        }
    }

    /// The ISIN, if the share is known by one.
    pub fn isin(&self) -> Option<Isin> {
        self.0.parse().ok()
    }
}

impl From<Isin> for ShareId {
    fn from(isin: Isin) -> Self {
        Self(isin.into())
    }
}

impl FromStr for ShareId {
    type Err = ShareIdError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let value = raw.trim().to_ascii_uppercase();
        let Some(symbol) = value.strip_prefix(US) else {
            return Ok(value.parse::<Isin>()?.into());
        };
        let fits = (1..=LONGEST_SYMBOL).contains(&symbol.len())
            && symbol.starts_with(|letter: char| letter.is_ascii_uppercase())
            && symbol
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'.');
        fits.then(|| Self(value.clone()))
            .ok_or(ShareIdError::Symbol)
    }
}

impl fmt::Display for ShareId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_both_countries() {
        let reliance: ShareId = "ine002a01018".parse().unwrap();
        assert_eq!(reliance.market(), Market::India);
        assert_eq!(reliance.isin().unwrap().as_str(), "INE002A01018");
        assert_eq!(reliance.us_symbol(), None);
        let apple: ShareId = " us:brk.b ".parse().unwrap();
        assert_eq!(apple.market(), Market::UnitedStates);
        assert_eq!(apple.us_symbol(), Some("BRK.B"));
        assert_eq!(apple.isin(), None);
        assert_eq!(apple.to_string(), "US:BRK.B");
        assert_eq!(apple.typed("BRK.B"), "US:BRK.B");
        assert_eq!(reliance.typed("RELIANCE"), "RELIANCE");
    }

    /// Symbols become a part of questions to a database.
    #[test]
    fn odd_symbols_are_refused() {
        for bad in ["US:", "US:A'B", "US:A B", "US:.A", "US:ABCDEFGHIJK", "AAPL"] {
            assert!(bad.parse::<ShareId>().is_err(), "{bad}");
        }
        assert!(ShareId::us("X' OR '1").is_err());
    }
}
