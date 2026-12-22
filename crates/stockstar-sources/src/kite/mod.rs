//! A read-only client for Kite Connect, the broker's API.
//!
//! It can log in, list shares and read daily prices. It has no order code, and
//! must never get any.

mod candles;
mod client;
mod error;
mod instruments;
mod session;

pub use client::{Kite, PAGE_DAYS};
pub use error::KiteError;
pub use session::{LoginError, Session, login_url, request_token_from};
