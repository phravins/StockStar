use jiff::{Timestamp, civil::Date};
use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};
use stockstar_core::{Isin, Listing};

use crate::{
    Store, StoreError,
    read::parsed,
    write::{follow_new_isins, instant},
};

/// The kind of a company whose results have not been imported, so that nothing
/// says whether it is a lender.
pub(crate) const KIND_UNKNOWN: &str = "unknown";

const COLUMNS: &str = "SELECT isin, symbol, name, small, on_bse FROM listing";

impl Store {
    /// Replaces the list of shares. Names and symbols change, so companies that
    /// are known only from the list follow it.
    pub fn save_listings(
        &mut self,
        listings: &[Listing],
        fetched_at: Timestamp,
    ) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM listing", [])?;
        let mut add = tx.prepare_cached(
            "INSERT INTO listing (isin, symbol, name, small, on_bse) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for share in listings {
            let isin = share.isin.as_str();
            add.execute(params![
                isin,
                share.symbol,
                share.name,
                share.small,
                share.on_bse
            ])?;
        }
        drop(add);
        tx.execute(
            "INSERT INTO listing_fetch (id, fetched_at) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET fetched_at = excluded.fetched_at",
            [instant(fetched_at)],
        )?;
        follow_new_isins(&tx)?;
        tx.execute(
            "UPDATE company SET symbol = l.symbol,
                 name = CASE entity_kind WHEN ?1 THEN l.name ELSE company.name END
             FROM listing l WHERE l.isin = company.isin",
            [KIND_UNKNOWN],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// When the list of shares was fetched, if there is one.
    pub fn listings_date(&self) -> Result<Option<Timestamp>, StoreError> {
        let sql = "SELECT fetched_at FROM listing_fetch";
        Ok(self
            .db
            .query_row(sql, [], |row| parsed(row, 0))
            .optional()?)
    }

    pub fn listings(&self) -> Result<Vec<Listing>, StoreError> {
        let mut statement = self
            .db
            .prepare_cached(&format!("{COLUMNS} ORDER BY symbol"))?;
        let rows = statement.query_map([], listing)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Finds a share by its exact ISIN or symbol, ignoring case.
    pub fn listing(&self, isin_or_symbol: &str) -> Result<Option<Listing>, StoreError> {
        let wanted = isin_or_symbol.trim().to_ascii_uppercase();
        let mut statement = self
            .db
            .prepare_cached(&format!("{COLUMNS} WHERE isin = ?1 OR symbol = ?1"))?;
        Ok(statement.query_row([wanted], listing).optional()?)
    }

    /// Finds shares whose symbol, name or ISIN contains every word, with the
    /// closest matches first.
    pub fn search_listings(&self, text: &str, limit: usize) -> Result<Vec<Listing>, StoreError> {
        let text = text.trim().to_uppercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut found: Vec<(u8, Listing)> = Vec::new();
        for share in self.listings()? {
            let name = share.name.to_uppercase();
            let place = if share.symbol == text || share.isin.as_str() == text {
                0
            } else if share.symbol.starts_with(&text) {
                1
            } else if name.starts_with(&text) {
                2
            } else if words
                .iter()
                .all(|w| name.contains(w) || share.symbol.contains(w))
            {
                3
            } else {
                continue;
            };
            found.push((place, share));
        }
        found.sort_by(|(a, x), (b, y)| (a, &x.symbol).cmp(&(b, &y.symbol)));
        Ok(found
            .into_iter()
            .map(|(_, share)| share)
            .take(limit)
            .collect())
    }

    /// Starts to keep data for these shares. Companies that are already stored
    /// stay as they are.
    pub fn add_companies(&mut self, listings: &[Listing]) -> Result<(), StoreError> {
        let tx = self.db.transaction()?;
        let mut add = tx.prepare_cached(
            "INSERT INTO company (isin, name, symbol, entity_kind) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (isin) DO NOTHING",
        )?;
        for share in listings {
            let isin = share.isin.as_str();
            add.execute(params![isin, share.name, share.symbol, KIND_UNKNOWN])?;
        }
        drop(add);
        tx.commit()?;
        Ok(())
    }

    /// Adds days on which the market was open.
    pub fn save_market_days(&mut self, days: &[Date]) -> Result<(), StoreError> {
        let tx = self.db.transaction()?;
        let mut add =
            tx.prepare_cached("INSERT INTO market_day (day) VALUES (?1) ON CONFLICT DO NOTHING")?;
        for day in days {
            add.execute([day.to_string()])?;
        }
        drop(add);
        tx.commit()?;
        Ok(())
    }

    /// Every day on which the market is known to have been open, oldest first.
    pub fn market_days(&self) -> Result<Vec<Date>, StoreError> {
        let mut statement = self
            .db
            .prepare_cached("SELECT day FROM market_day ORDER BY day")?;
        let rows = statement.query_map([], |row| parsed(row, 0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// How many days the market was open from the first to the last day, and on
    /// how many of them the price of this share is held back.
    pub(crate) fn count_market_days(
        &self,
        isin: &Isin,
        first: Date,
        last: Date,
    ) -> Result<(u32, u32), StoreError> {
        let sql = "SELECT
                (SELECT COUNT(*) FROM market_day WHERE day BETWEEN ?2 AND ?3),
                (SELECT COUNT(*) FROM held_bar h JOIN market_day m ON m.day = h.day
                 WHERE h.isin = ?1 AND h.day BETWEEN ?2 AND ?3)";
        let mut statement = self.db.prepare_cached(sql)?;
        let range = params![isin.as_str(), first.to_string(), last.to_string()];
        Ok(statement.query_row(range, |row| Ok((row.get(0)?, row.get(1)?)))?)
    }
}

fn listing(row: &Row) -> rusqlite::Result<Listing> {
    let isin: Isin = parsed(row, 0)?;
    Ok(Listing {
        isin,
        symbol: row.get(1)?,
        name: row.get(2)?,
        small: row.get(3)?,
        on_bse: row.get(4)?,
    })
}
