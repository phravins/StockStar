//! Types and rules shared by every part of StockStar.
//!
//! This crate does no network or disk access, so everything in it can be
//! tested with plain values.

mod date;
mod filing;
mod isin;
mod metric;
mod period;
mod price;
pub mod rating;
mod text;

pub use date::{from_india_time, parse_date, to_india_time};
pub use filing::{
    AccountingStandard, Basis, Currency, DateOrigin, EntityKind, Figure, FilingDate, FilingRecord,
    HeldFact, IsinOrigin, SourceKind, SourceRecord, StoredFigure, UnknownCode,
};
pub use isin::{Isin, IsinError};
pub use metric::{Metric, MetricKind};
pub use period::{Period, PeriodError, PeriodLength};
pub use price::{DailyBar, HeldBar, PriceFetch};
pub use text::clean_text;
