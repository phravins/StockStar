use jiff::{Timestamp, civil::Date};
use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};
use stockstar_core::{Listing, Market, ShareId};

use crate::{
    Store, StoreError,
    read::{parsed, parsed_or_null},
    write::{follow_new_isins, instant},
};

/// The kind of a company whose results have not been imported, so that nothing
/// says whether it is a lender.
pub(crate) const KIND_UNKNOWN: &str = "unknown";

const COLUMNS: &str = "SELECT share, symbol, name, venue, small, bse_code, cik FROM listing";

/// True in SQL for the shares of one market, which is the second parameter.
const OF_MARKET: &str = "(CASE WHEN share LIKE 'US:%' THEN 'us' ELSE 'india' END) = ?1";

fn code(market: Market) -> &'static str {
    match market {
        Market::India => "india",
        Market::UnitedStates => "us",
    }
}

impl Store {
    /// Replaces the list of shares of one market. Names and symbols change, so
    /// companies that are known only from the list follow it.
    pub fn save_listings(
        &mut self,
        market: Market,
        listings: &[Listing],
        fetched_at: Timestamp,
    ) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            &format!("DELETE FROM listing WHERE {OF_MARKET}"),
            [code(market)],
        )?;
        let mut add = tx.prepare_cached(
            "INSERT INTO listing (share, symbol, name, venue, small, bse_code, cik)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for listing in listings {
            add.execute(params![
                listing.id.as_str(),
                listing.symbol,
                listing.name,
                listing.venue.code(),
                listing.small,
                listing.bse_code,
                listing.cik,
            ])?;
        }
        drop(add);
        tx.execute(
            "INSERT INTO listing_fetch (market, fetched_at) VALUES (?1, ?2)
             ON CONFLICT (market) DO UPDATE SET fetched_at = excluded.fetched_at",
            [code(market), &instant(fetched_at)],
        )?;
        if market == Market::India {
            follow_new_isins(&tx)?;
        }
        tx.execute(
            "UPDATE company SET symbol = l.symbol,
                 name = CASE entity_kind WHEN ?1 THEN l.name ELSE company.name END
             FROM listing l WHERE l.share = company.share",
            [KIND_UNKNOWN],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// When the list of a market's shares was fetched, if there is one.
    pub fn listings_date(&self, market: Market) -> Result<Option<Timestamp>, StoreError> {
        let sql = "SELECT fetched_at FROM listing_fetch WHERE market = ?1";
        Ok(self
            .db
            .query_row(sql, [code(market)], |row| parsed(row, 0))
            .optional()?)
    }

    pub fn listings(&self, market: Market) -> Result<Vec<Listing>, StoreError> {
        let mut statement = self
            .db
            .prepare_cached(&format!("{COLUMNS} WHERE {OF_MARKET} ORDER BY symbol"))?;
        let rows = statement.query_map([code(market)], listing)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Finds a share by its exact ISIN, symbol or BSE number, ignoring case.
    /// When a symbol is used in both countries, it stands for the share in
    /// India.
    pub fn listing(&self, name: &str) -> Result<Option<Listing>, StoreError> {
        let wanted = name.trim().to_ascii_uppercase();
        let mut statement = self.db.prepare_cached(&format!(
            "{COLUMNS} WHERE share = ?1 OR symbol = ?1 OR bse_code = ?1
             ORDER BY share LIKE 'US:%' LIMIT 1"
        ))?;
        Ok(statement.query_row([wanted], listing).optional()?)
    }

    /// Finds shares whose symbol, name or ISIN contains every word, with the
    /// closest matches first, and those in India before the others.
    pub fn search_listings(&self, text: &str, limit: usize) -> Result<Vec<Listing>, StoreError> {
        let text = text.trim().to_uppercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut found: Vec<(u8, Market, Listing)> = Vec::new();
        for market in [Market::India, Market::UnitedStates] {
            for listing in self.listings(market)? {
                let name = listing.name.to_uppercase();
                let symbol = &listing.symbol;
                let exact = *symbol == text
                    || listing.id.as_str() == text
                    || listing.bse_code.as_ref() == Some(&text);
                let has = |word: &&str| name.contains(word) || symbol.contains(word);
                let place = if exact {
                    0
                } else if symbol.starts_with(&text) {
                    1
                } else if name.starts_with(&text) {
                    2
                } else if words.iter().all(has) {
                    3
                } else {
                    continue;
                };
                found.push((place, market, listing));
            }
        }
        found.sort_by(|(a, m, x), (b, n, y)| (a, m, &x.symbol).cmp(&(b, n, &y.symbol)));
        Ok(found
            .into_iter()
            .map(|(.., listing)| listing)
            .take(limit)
            .collect())
    }

    /// Starts to keep data for these shares. Companies that are already stored
    /// stay as they are.
    pub fn add_companies(&mut self, listings: &[Listing]) -> Result<(), StoreError> {
        let tx = self.db.transaction()?;
        let mut add = tx.prepare_cached(
            "INSERT INTO company (share, name, symbol, entity_kind) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (share) DO NOTHING",
        )?;
        for listing in listings {
            let id = listing.id.as_str();
            add.execute(params![id, listing.name, listing.symbol, KIND_UNKNOWN])?;
        }
        drop(add);
        tx.commit()?;
        Ok(())
    }

    /// Adds days on which the market in India was open.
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

    /// Every day on which the market in India is known to have been open, oldest
    /// first.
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
        share: &ShareId,
        first: Date,
        last: Date,
    ) -> Result<(u32, u32), StoreError> {
        let sql = "SELECT
                (SELECT COUNT(*) FROM market_day WHERE day BETWEEN ?2 AND ?3),
                (SELECT COUNT(*) FROM held_bar h JOIN market_day m ON m.day = h.day
                 WHERE h.share = ?1 AND h.day BETWEEN ?2 AND ?3)";
        let mut statement = self.db.prepare_cached(sql)?;
        let range = params![share.as_str(), first.to_string(), last.to_string()];
        Ok(statement.query_row(range, |row| Ok((row.get(0)?, row.get(1)?)))?)
    }
}

fn listing(row: &Row) -> rusqlite::Result<Listing> {
    Ok(Listing {
        id: parsed(row, 0)?,
        symbol: row.get(1)?,
        name: row.get(2)?,
        venue: parsed(row, 3)?,
        small: row.get(4)?,
        bse_code: parsed_or_null(row, 5)?,
        cik: row.get(6)?,
    })
}
