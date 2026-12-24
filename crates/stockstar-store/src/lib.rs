//! The local SQLite store. Screens and commands read from here only, and every
//! value comes back with the file, date and version it was taken from.

mod collected;
mod error;
mod listings;
mod migrate;
mod prices;
mod rates;
mod read;
mod watchlist;
mod write;

use std::{path::Path, time::Duration};

pub use collected::StoredResults;
pub use error::StoreError;
pub use prices::{PriceHistory, PriceUpdate, StoredBar};
pub use read::{CompanySummary, StoredFiling};
use rusqlite::Connection;
pub use write::Saved;

pub struct Store {
    db: Connection,
}

impl Store {
    /// Opens the database, creating or upgrading it when needed.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::prepare(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut db: Connection) -> Result<Self, StoreError> {
        db.busy_timeout(Duration::from_secs(5))?;
        // Lets the screens read while a background task writes.
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        migrate::run(&mut db)?;
        Ok(Self { db })
    }
}
