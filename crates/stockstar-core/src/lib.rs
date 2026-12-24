//! Types and rules shared by every part of StockStar.
//!
//! This crate does no network or disk access, so everything in it can be
//! tested with plain values.

mod compare;
mod date;
mod depositary;
mod exchange;
mod filing;
mod isin;
mod listing;
mod metric;
mod number;
mod period;
mod price;
pub mod rating;
mod scale;
mod share;
mod text;

pub use compare::{Comparison, Disputed, compare};
pub use date::{from_india_time, parse_date, to_india_time};
pub use depositary::Represents;
pub use exchange::{DollarRate, EuroRate, RateFetch};
pub use filing::{
    AccountingStandard, Basis, CollectedResults, Currency, DateOrigin, EntityKind, Figure,
    FilingDate, FilingRecord, HeldFact, IsinOrigin, NewerFiling, SourceKind, SourceRecord,
    StoredFigure, UnknownCode,
};
pub use isin::{Isin, IsinError};
pub use listing::{Listing, Venue};
pub use metric::{Metric, MetricKind};
pub use number::{Digits, group_indian, group_thousands};
pub use period::{Period, PeriodError, PeriodLength};
pub use price::{DailyBar, HeldBar, PriceFetch};
pub use scale::{SYMBOL_PAUSE_DAYS, before_listing, last_jump, new_owner_since, out_of_place};
pub use share::{Market, ShareId, ShareIdError};
pub use text::clean_text;
