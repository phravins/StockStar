use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// An International Securities Identification Number whose check digit has
/// been verified. This is the identity key for a company across all sources.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Isin(String);

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IsinError {
    #[error("an ISIN has 12 characters, but {0} were given")]
    Length(usize),
    #[error("an ISIN is two letters, nine letters or digits, then one check digit")]
    Format,
    #[error("the ISIN check digit is wrong, so it was probably mistyped")]
    CheckDigit,
}

impl Isin {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this can be the same share before or after a split. In India
    /// the ISIN then changes, but its first nine characters, which stand for
    /// the company and the kind of security, do not.
    pub fn is_same_line(&self, other: &Self) -> bool {
        self.0[..9] == other.0[..9]
    }

    /// The two-letter prefix, for example `IN` or `US`.
    pub fn country(&self) -> &str {
        &self.0[..2]
    }
}

impl FromStr for Isin {
    type Err = IsinError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let value = raw.trim().to_ascii_uppercase();
        let length = value.chars().count();
        if length != 12 {
            return Err(IsinError::Length(length));
        }
        let bytes = value.as_bytes();
        let well_formed = value.is_ascii()
            && bytes[..2].iter().all(u8::is_ascii_uppercase)
            && bytes[2..11].iter().all(u8::is_ascii_alphanumeric)
            && bytes[11].is_ascii_digit();
        if !well_formed {
            return Err(IsinError::Format);
        }
        if !luhn_is_valid(bytes) {
            return Err(IsinError::CheckDigit);
        }
        Ok(Self(value))
    }
}

/// Luhn over the digits, with letters expanded to two digits (A = 10).
fn luhn_is_valid(bytes: &[u8]) -> bool {
    let digits = bytes.iter().flat_map(|b| {
        let value = if b.is_ascii_digit() {
            b - b'0'
        } else {
            b - b'A' + 10
        };
        let tens = (value >= 10).then_some(value / 10);
        tens.into_iter().chain([value % 10])
    });
    let digits: Vec<u8> = digits.collect();
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            let d = if i % 2 == 1 { d * 2 } else { d };
            u32::from(if d > 9 { d - 9 } else { d })
        })
        .sum();
    sum.is_multiple_of(10)
}

impl TryFrom<String> for Isin {
    type Error = IsinError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<Isin> for String {
    fn from(value: Isin) -> Self {
        value.0
    }
}

impl fmt::Display for Isin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_known_good_numbers() {
        // Widely published examples, including the one in the ISO 6166 article.
        for good in [
            "US0378331005",
            "INE002A01018",
            "GB0002634946",
            "JP3633400001",
        ] {
            assert_eq!(
                good.parse::<Isin>().map(|i| i.to_string()),
                Ok(good.to_owned())
            );
        }
    }

    #[test]
    fn normalises_case_and_spaces() {
        assert_eq!(" ine002a01018 ".parse::<Isin>().unwrap().country(), "IN");
    }

    #[test]
    fn rejects_bad_numbers() {
        assert_eq!("INE002A01019".parse::<Isin>(), Err(IsinError::CheckDigit));
        assert_eq!("INE002A0101".parse::<Isin>(), Err(IsinError::Length(11)));
        assert_eq!("1NE002A01018".parse::<Isin>(), Err(IsinError::Format));
        assert_eq!("INE002A0101é".parse::<Isin>(), Err(IsinError::Format));
    }
}
