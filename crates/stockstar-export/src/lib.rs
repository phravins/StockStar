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
    Basis, Currency, DailyBar, Digits, Disputed, HeldBar, Market, NewerFiling, ShareId, SourceKind,
    StoredFigure,
    rating::{Assessment, Verdict},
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
    /// The data service that the figures are from, if they are not from filings.
    pub service: Option<&'static str>,
    /// Results that are filed but not among the figures.
    pub newer: Option<NewerFiling>,
    /// Oldest first.
    pub prices: Vec<DailyBar>,
    /// The closes of the second source: those on BSE for a share whose prices are
    /// those of NSE, and those on DoltHub in the United States.
    pub other_closes: BTreeMap<Date, Decimal>,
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

    /// The two places that closes are compared between.
    fn places(&self) -> [&'static str; 2] {
        match self.market() {
            Market::India => ["NSE", "BSE"],
            Market::UnitedStates => ["Twelve Data", "DoltHub"],
        }
    }

    /// What to say in red, next to stars.
    fn notice(&self) -> Option<&'static str> {
        let assessment = self.assessment.as_ref()?;
        matches!(assessment.verdict, Verdict::Rated { .. }).then_some(DOUBLE_CHECK)
    }

    fn sources(&self) -> String {
        let prices = match (self.market(), self.quality.source) {
            (Market::India, _) => "Prices of NSE and BSE: Upstox, for private use only.",
            (_, Some(SourceKind::TwelveData)) => {
                "Prices: Twelve Data, private use only (compared: post-no-preference/stocks, DoltHub, CC BY-SA 4.0)."
            }
            _ => "Prices: post-no-preference/stocks on DoltHub, CC BY-SA 4.0.",
        };
        let results = match (self.service, self.market()) {
            (Some(name), _) => {
                format!("Results: {name}, a data service, not the official filings.")
            }
            (None, Market::India) => "Results: the company's filings.".to_owned(),
            (None, Market::UnitedStates) => "Results: filings with the SEC.".to_owned(),
        };
        let rate = match self.is_converted() {
            true => " Exchange rate: ECB.",
            false => "",
        };
        format!("{prices} {results}{rate}")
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
    /// Where the last price came from.
    pub source: Option<SourceKind>,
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
const DOUBLE_CHECK: &str = "Double-check before you invest. Stars come from fixed rules and can be \
     wrong. Compare the figures with the company's report.";
