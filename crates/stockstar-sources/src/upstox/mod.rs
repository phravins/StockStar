//! Daily prices and the list of shares from Upstox, a stock broker whose price
//! history is open to everyone without a login. Results need a token of the
//! user. Its policy allows private use only.

mod candles;
mod client;
mod error;
mod shares;
mod token;

pub use client::{Exchange, Upstox};
pub use error::UpstoxError;
pub use token::{Token, TokenFile};
