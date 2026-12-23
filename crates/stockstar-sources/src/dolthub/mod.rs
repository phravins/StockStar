//! Daily prices of shares in the United States from the open database
//! `post-no-preference/stocks` on DoltHub. It needs no account.
//!
//! The database is under the license CC BY-SA 4.0. Its makers do not say where
//! they collect the prices, so they are shown but not used for ratings.

mod client;
mod splits;

pub use client::{DoltHub, DoltHubError, Found, MOST_SYMBOLS};
