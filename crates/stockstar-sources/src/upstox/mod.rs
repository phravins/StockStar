//! Daily prices and the list of shares from Upstox, a stock broker whose price
//! history is open to everyone without a login. Its policy allows private use
//! only.

mod candles;
mod client;
mod error;
mod shares;

pub use client::{Exchange, Upstox};
pub use error::UpstoxError;
