//! Daily prices from Upstox, a stock broker whose price history is open to
//! everyone without a login. Its policy allows private use only.

mod candles;
mod client;
mod error;

pub use client::Upstox;
pub use error::UpstoxError;
