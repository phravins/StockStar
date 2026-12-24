//! Results of companies on NSE from the data service Fincrux. It needs a free
//! key of the user, which allows 5 requests a day for personal research.
//!
//! These are not the official filings: the service has collected them, and it
//! does not say from where. So they are checked before they are used, stored
//! apart from the filings, and every rating from them says so. Amounts are
//! rounded to whole crore.

mod client;
mod results;

pub use client::{Fincrux, FincruxError};
