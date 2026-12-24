use std::{fmt, str::FromStr};

use jiff::{
    Timestamp,
    civil::{Date, Time},
};
use rust_decimal::Decimal;
use thiserror::Error;

use crate::{Metric, Period, ShareId, clean_text};

/// A stored or typed code that StockStar does not know.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown {what}: {code}")]
pub struct UnknownCode {
    what: &'static str,
    code: String,
}

impl UnknownCode {
    pub fn new(what: &'static str, code: &str) -> Self {
        Self {
            what,
            code: clean_text(code),
        }
    }
}

/// Defines an enum that is stored as a fixed text code.
macro_rules! coded_enum {
    ($(#[$meta:meta])* $name:ident, $what:literal { $($(#[$doc:meta])* $variant:ident = $code:literal, $label:literal;)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        #[serde(try_from = "String", into = "&'static str")]
        pub enum $name { $($(#[$doc])* $variant,)* }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant,)*];

            /// The stable name used in the database.
            pub const fn code(self) -> &'static str {
                match self { $(Self::$variant => $code,)* }
            }

            pub const fn label(self) -> &'static str {
                match self { $(Self::$variant => $label,)* }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.pad(self.label())
            }
        }

        impl std::str::FromStr for $name {
            type Err = $crate::UnknownCode;

            fn from_str(raw: &str) -> Result<Self, Self::Err> {
                Self::ALL
                    .iter()
                    .copied()
                    .find(|v| v.code() == raw)
                    .ok_or_else(|| $crate::UnknownCode::new($what, raw))
            }
        }

        impl TryFrom<String> for $name {
            type Error = $crate::UnknownCode;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                value.parse()
            }
        }

        impl From<$name> for &'static str {
            fn from(value: $name) -> Self {
                value.code()
            }
        }
    };
}
pub(crate) use coded_enum;

coded_enum! {
    /// Whether figures cover the company alone or the whole group. The two
    /// are stored apart and never mixed.
    Basis, "basis" {
        Standalone = "standalone", "Standalone";
        Consolidated = "consolidated", "Consolidated";
    }
}

coded_enum! {
    AccountingStandard, "accounting standard" {
        IndAs = "ind_as", "Ind AS";
        /// The older Indian standards, still used by banks and many SMEs.
        IndianGaap = "indian_gaap", "Indian GAAP";
        UsGaap = "us_gaap", "US GAAP";
        Ifrs = "ifrs", "IFRS";
        JGaap = "j_gaap", "J-GAAP";
        /// Data services do not say which one the results follow.
        Unstated = "unstated", "standard not stated";
    }
}

coded_enum! {
    /// Lenders need their own rating rules, so the kind is stored on import.
    EntityKind, "company kind" {
        General = "general", "General";
        Nbfc = "nbfc", "Lender";
        Bank = "bank", "Bank";
        Reit = "reit", "Property trust";
        /// Also shell companies that only look for a business to buy.
        Fund = "fund", "Fund or shell";
    }
}

coded_enum! {
    SourceKind, "source" {
        NseFiling = "nse_filing", "Company filing";
        UpstoxApi = "upstox_api", "Upstox";
        /// The prices of BSE, used for shares that trade only there.
        UpstoxBse = "upstox_bse", "Upstox, BSE";
        SecEdgar = "sec_edgar", "SEC EDGAR";
        DoltHub = "dolthub", "DoltHub";
        TwelveData = "twelvedata", "Twelve Data";
        /// Results that a data service collected, not the filings themselves.
        Fincrux = "fincrux", "Fincrux";
    }
}

coded_enum! {
    /// How the filing date became known.
    DateOrigin, "date origin" {
        User = "user", "entered by you";
        FileName = "file_name", "read from the file name";
        Source = "source", "stated by the source";
        /// Data services do not say when results were filed.
        Fetched = "fetched", "the day on which it was fetched";
    }
}

coded_enum! {
    /// How the ISIN became known. Only `Filing` proves that the file itself
    /// names the share.
    IsinOrigin, "ISIN origin" {
        Filing = "filing", "stated in the filing";
        /// The share has had a new ISIN since, as after a split.
        Former = "former", "new since the filing, which states the former one";
        Listing = "listing", "looked up by the symbol in the filing";
        User = "user", "entered by you";
        /// In the United States a share is known by its symbol, not its ISIN.
        Registrant = "registrant", "looked up by the symbol at the SEC";
        Service = "service", "looked up by the symbol at the data service";
    }
}

/// A three-letter ISO 4217 currency code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Currency([u8; 3]);

impl Currency {
    pub const INR: Self = Self(*b"INR");
    pub const USD: Self = Self(*b"USD");
    pub const EUR: Self = Self(*b"EUR");
    /// The code of ISO 4217 for things that are no money, such as a number of
    /// shares.
    pub const NONE: Self = Self(*b"XXX");

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or("???")
    }
}

impl FromStr for Currency {
    type Err = UnknownCode;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.as_bytes() {
            &[a, b, c] if [a, b, c].iter().all(u8::is_ascii_uppercase) => Ok(Self([a, b, c])),
            _ => Err(UnknownCode::new("currency", raw)),
        }
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// When a filing became public. This is the date that later stops a backtest
/// from seeing results before the market did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilingDate {
    pub date: Date,
    pub time: Option<Time>,
    pub origin: DateOrigin,
}

/// Where a file came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRecord {
    pub kind: SourceKind,
    pub file_name: String,
    /// SHA-256 of the exact bytes, in lower-case hex.
    pub sha256: String,
    pub byte_len: u64,
    pub fetched_at: Timestamp,
}

/// One number from a filing, in full units: rupees or dollars, not crores or
/// millions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Figure {
    pub metric: Metric,
    pub period: Period,
    pub value: Decimal,
    pub currency: Currency,
    /// The tag the value was read from, kept so it can be found in the file.
    pub tag: String,
}

/// A figure together with everything needed to trace it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFigure {
    pub figure: Figure,
    /// What the filing before this one gave for the same period, if it had the
    /// figure too. Another value there means that the company changed what it
    /// counts, for example after it sold a part of its business.
    pub before: Option<Decimal>,
    pub standard: AccountingStandard,
    pub audited: Option<bool>,
    pub filed: FilingDate,
    pub isin_origin: IsinOrigin,
    pub version: u32,
    pub file_name: String,
    pub sha256: String,
    pub fetched_at: Timestamp,
}

/// A value that was found but could not be used safely. It is kept with its
/// reason so that a gap can be explained, and it is never scored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldFact {
    pub metric: Metric,
    pub tag: String,
    pub reason: String,
}

/// A parsed filing, ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilingRecord {
    pub share: ShareId,
    pub isin_origin: IsinOrigin,
    pub company_name: String,
    pub symbol: Option<String>,
    pub entity_kind: EntityKind,
    pub basis: Basis,
    pub standard: AccountingStandard,
    pub audited: Option<bool>,
    /// The period the filing reports on, usually one quarter.
    pub period: Period,
    pub filed: FilingDate,
    /// The number of the filing, when one file holds many of them.
    pub accession: Option<String>,
    /// The name of the form, for example 10-K, if the source has one.
    pub form: Option<String>,
    pub source: SourceRecord,
    pub figures: Vec<Figure>,
    pub held: Vec<HeldFact>,
}

/// The results of a company as a data service has collected them. They are not
/// the filings themselves, so they are stored apart and never mixed with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectedResults {
    pub share: ShareId,
    pub entity_kind: EntityKind,
    pub basis: Basis,
    pub source: SourceRecord,
    /// What all shares cost on the day on which the service was asked.
    pub market_value: Option<Decimal>,
    pub figures: Vec<Figure>,
    pub held: Vec<HeldFact>,
}

/// The latest results of a company, if they are filed but their figures are not
/// in the data of the source. All figures there are then older than these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewerFiling {
    /// The name of the form, for example 20-F.
    pub form: String,
    pub period_end: Date,
    pub filed: Date,
}

impl fmt::Display for NewerFiling {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "newer results to {}, filed {} as form {}, are at the SEC, but its open data does not \
             have their figures yet",
            self.period_end, self.filed, self.form
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for basis in Basis::ALL {
            assert_eq!(basis.code().parse(), Ok(*basis));
        }
        for standard in AccountingStandard::ALL {
            assert_eq!(standard.code().parse(), Ok(*standard));
        }
    }

    #[test]
    fn currency_is_three_capitals() {
        assert_eq!("INR".parse(), Ok(Currency::INR));
        for bad in ["inr", "IN", "RUPEE", "IN1"] {
            assert!(bad.parse::<Currency>().is_err(), "{bad}");
        }
    }

    #[test]
    fn unknown_codes_are_safe_to_print() {
        let error = "x\u{1b}[31m".parse::<Basis>().unwrap_err();
        assert_eq!(error.to_string(), "unknown basis: x[31m");
    }
}
