//! Results that companies filed with the Securities and Exchange Commission
//! (SEC) of the United States, from its open data service EDGAR. Companies
//! from other countries that are listed there file with it too.
//!
//! The service needs no account. It asks for at most ten requests a second.

mod client;
mod companies;
mod debt;
mod facts;
mod tags;

pub use client::{Filed, Sec, SecError};
pub use companies::cik_of;
