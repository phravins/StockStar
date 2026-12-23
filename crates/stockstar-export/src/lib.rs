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
use jiff::civil::Date;
pub use pdf::pdf;
use stockstar_core::{Basis, DailyBar, Disputed, HeldBar, Isin, StoredFigure, rating::Assessment};
use thiserror::Error;
pub use workbook::workbook;

/// Everything about one company that goes into the files.
#[derive(Debug, Clone)]
pub struct Report {
    pub name: String,
    pub symbol: String,
    pub isin: Isin,
    /// The day on which the files are made.
    pub made: Date,
    /// The basis of all figures, if there are any.
    pub basis: Option<Basis>,
    pub figures: Vec<StoredFigure>,
    /// Oldest first.
    pub prices: Vec<DailyBar>,
    pub quality: PriceQuality,
    pub assessment: Option<Assessment>,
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
const PRIVATE_USE: &str = "Prices: Upstox, for private use only. Results: filings on NSE.";
