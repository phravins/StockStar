//! Writes what is known about one company as files: a PDF to read or print, an
//! Excel workbook and CSV files to work with.
//!
//! The tables are made once, and every kind of file is written from them.

mod csv_files;
mod pdf;
mod table;
mod tables;
#[cfg(test)]
mod tests;
mod workbook;

pub use csv_files::csv_files;
use std::collections::BTreeMap;

use jiff::civil::Date;
pub use pdf::pdf;
use rust_decimal::Decimal;
use stockstar_core::{
    Basis, Currency, DailyBar, Digits, Disputed, HeldBar, Market, NewerFiling, ShareId,
    StoredFigure, rating::Assessment,
};
use thiserror::Error;
pub use workbook::workbook;

/// Everything about one company that goes into the files.
#[derive(Debug, Clone)]
pub struct Report {
    pub name: String,
    pub symbol: String,
    pub share: ShareId,
    /// The exchanges, for example "NSE and BSE".
    pub traded_on: String,
    /// The day on which the files are made.
    pub made: Date,
    /// The basis of all figures, if there are any.
    pub basis: Option<Basis>,
    pub figures: Vec<StoredFigure>,
    /// Results that are filed but not among the figures.
    pub newer: Option<NewerFiling>,
    /// Oldest first.
    pub prices: Vec<DailyBar>,
    /// The closes on BSE of a share whose prices are those of NSE.
    pub bse_closes: BTreeMap<Date, Decimal>,
    pub quality: PriceQuality,
    pub assessment: Option<Assessment>,
}

impl Report {
    fn market(&self) -> Market {
        self.share.market()
    }

    fn digits(&self) -> Digits {
        self.market().digits()
    }

    /// Where the share is traded and what identifies it there.
    fn listed(&self) -> String {
        match self.share.isin() {
            Some(isin) => format!("{} on {}, ISIN {isin}", self.symbol, self.traded_on),
            None => format!("{} on {}, United States", self.symbol, self.traded_on),
        }
    }

    /// Whether the rating puts prices next to amounts in another currency.
    fn is_converted(&self) -> bool {
        let foreign = |stored: &StoredFigure| {
            let currency = stored.figure.currency;
            currency != self.market().currency() && currency != Currency::NONE
        };
        self.assessment.is_some() && self.figures.iter().any(foreign)
    }

    fn sources(&self) -> &'static str {
        match self.market() {
            Market::India => {
                "Prices of NSE and BSE: Upstox, for private use only. Results: the company's filings."
            }
            Market::UnitedStates if self.is_converted() => {
                "Prices: post-no-preference/stocks on DoltHub, CC BY-SA 4.0. Results: filings with the SEC. Exchange rate: ECB."
            }
            Market::UnitedStates => {
                "Prices: post-no-preference/stocks on DoltHub, CC BY-SA 4.0. Results: filings with the SEC."
            }
        }
    }
}

/// The sign or code that stands before an amount.
fn sign(currency: Currency) -> String {
    match currency.as_str() {
        "INR" => "₹".to_owned(),
        code => code.to_owned(),
    }
}

/// How complete the prices are, and what was found when they were checked.
#[derive(Debug, Clone, Default)]
pub struct PriceQuality {
    /// The first and last day that were asked for.
    pub asked: Option<(Date, Date)>,
    pub compared_days: u32,
    pub missing_days: u32,
    pub held: Vec<HeldBar>,
    pub disputed: Vec<Disputed>,
}

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("the PDF could not be made: {0}")]
    Pdf(String),
    #[error("the Excel file could not be made: {0}")]
    Workbook(#[from] rust_xlsxwriter::XlsxError),
    #[error("the CSV file could not be made: {0}")]
    Csv(#[from] csv::Error),
}

const NOT_ADVICE: &str = "Stars come from fixed rules and are not investment advice.";
