//! Daily prices of shares in the United States from Twelve Data. It needs a
//! free key of the user, which allows 8 requests a minute and 800 a day for
//! private use only.
//!
//! One request gives ten years of a share within seconds. The prices are
//! adjusted for splits, and DoltHub gives a second opinion on the last year.

mod client;

pub use client::{TwelveData, TwelveDataError};
