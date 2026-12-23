//! Types and rules shared by every part of StockStar.
//!
//! This crate does no network or disk access, so everything in it can be
//! tested with plain values.

mod compare;
mod date;
mod filing;
mod isin;
mod listing;
mod metric;
mod number;
mod period;
mod price;
pub mod rating;
mod scale;
mod text;

pub use compare::{Comparison, Disputed, compare};
pub use date::{from_india_time, parse_date, to_india_time};
pub use filing::{
    AccountingStandard, Basis, Currency, DateOrigin, EntityKind, Figure, FilingDate, FilingRecord,
    HeldFact, IsinOrigin, SourceKind, SourceRecord, StoredFigure, UnknownCode,
};
pub use isin::{Isin, IsinError};
pub use listing::Listing;
pub use metric::{Metric, MetricKind};
pub use number::group_indian;
pub use period::{Period, PeriodError, PeriodLength};
pub use price::{DailyBar, HeldBar, PriceFetch};
pub use scale::{before_listing, last_jump, out_of_place};
pub use text::clean_text;
