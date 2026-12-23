use stockstar_core::ShareId;

use crate::{CompanySummary, Store, StoreError};

impl Store {
    /// The companies that the user follows.
    pub fn watchlist(&self) -> Result<Vec<CompanySummary>, StoreError> {
        self.query_companies(None, true)
    }

    /// Puts a stored company on the watchlist.
    pub fn watch(&mut self, share: &ShareId) -> Result<(), StoreError> {
        let sql = "INSERT INTO watched SELECT share FROM company WHERE share = ?1
                   ON CONFLICT DO NOTHING";
        self.db.execute(sql, [share.as_str()])?;
        Ok(())
    }

    /// Takes a company off the watchlist. Everything about it stays stored.
    pub fn unwatch(&mut self, share: &ShareId) -> Result<(), StoreError> {
        let sql = "DELETE FROM watched WHERE share = ?1";
        self.db.execute(sql, [share.as_str()])?;
        Ok(())
    }
}
