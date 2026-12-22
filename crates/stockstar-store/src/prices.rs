use jiff::{Timestamp, civil::Date};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use stockstar_core::{DailyBar, HeldBar, Instrument, Isin, PriceFetch, SourceKind};

use crate::{Store, StoreError, read::parsed, write::instant};

/// What is known about a company's price history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceHistory {
    pub symbol: String,
    /// Every day from here to `asked_to` has been asked for.
    pub asked_from: Date,
    pub asked_to: Date,
    pub first: Option<DailyBar>,
    pub last: Option<DailyBar>,
    pub days: u32,
    pub held: Vec<HeldBar>,
}

/// New prices for one company, saved together or not at all.
#[derive(Debug, Clone)]
pub struct PriceUpdate {
    pub symbol: String,
    pub asked_from: Date,
    pub asked_to: Date,
    pub fetches: Vec<PriceFetch>,
    /// Drops the stored history first. Used when the source has changed past
    /// prices, because old and new prices must not be mixed.
    pub replace: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBar {
    pub bar: DailyBar,
    pub source: SourceKind,
    pub fetched_at: Timestamp,
    pub sha256: String,
}

impl Store {
    pub fn price_history(&self, isin: &Isin) -> Result<Option<PriceHistory>, StoreError> {
        let sql = "SELECT symbol, asked_from, asked_to,
                       (SELECT COUNT(*) FROM price_bar b WHERE b.isin = h.isin)
                   FROM price_history h WHERE isin = ?1";
        let history = self.db.query_row(sql, [isin.as_str()], |row| {
            Ok(PriceHistory {
                symbol: row.get(0)?,
                asked_from: parsed(row, 1)?,
                asked_to: parsed(row, 2)?,
                days: row.get(3)?,
                first: None,
                last: None,
                held: Vec::new(),
            })
        });
        let Some(mut history) = history.optional()? else {
            return Ok(None);
        };
        history.first = self.edge_bar(isin, "ASC")?;
        history.last = self.edge_bar(isin, "DESC")?;
        let mut held = self
            .db
            .prepare_cached("SELECT day, reason FROM held_bar WHERE isin = ?1 ORDER BY day")?;
        let rows = held.query_map([isin.as_str()], |row| {
            Ok(HeldBar {
                day: parsed(row, 0)?,
                reason: row.get(1)?,
            })
        })?;
        history.held = rows.collect::<Result<_, _>>()?;
        Ok(Some(history))
    }

    fn edge_bar(&self, isin: &Isin, order: &'static str) -> Result<Option<DailyBar>, StoreError> {
        let sql = format!(
            "SELECT day, open, high, low, close, volume FROM price_bar
             WHERE isin = ?1 ORDER BY day {order} LIMIT 1"
        );
        let mut statement = self.db.prepare_cached(&sql)?;
        Ok(statement.query_row([isin.as_str()], bar).optional()?)
    }

    /// The most recent `limit` days, oldest first.
    pub fn latest_prices(&self, isin: &Isin, limit: u32) -> Result<Vec<StoredBar>, StoreError> {
        let mut statement = self.db.prepare_cached(
            "SELECT b.day, b.open, b.high, b.low, b.close, b.volume, f.source, f.fetched_at, f.sha256
             FROM price_bar b JOIN price_fetch f ON f.id = b.fetch_id
             WHERE b.isin = ?1 ORDER BY b.day DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![isin.as_str(), limit], |row| {
            Ok(StoredBar {
                bar: bar(row)?,
                source: parsed(row, 6)?,
                fetched_at: parsed(row, 7)?,
                sha256: row.get(8)?,
            })
        })?;
        let mut bars: Vec<StoredBar> = rows.collect::<Result<_, _>>()?;
        bars.reverse();
        Ok(bars)
    }

    pub fn save_prices(&mut self, isin: &Isin, update: &PriceUpdate) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if update.replace {
            // The fetches and prices go with it.
            tx.execute("DELETE FROM price_history WHERE isin = ?1", [isin.as_str()])?;
        }
        tx.execute(
            "INSERT INTO price_history (isin, symbol, asked_from, asked_to) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (isin) DO UPDATE SET
                 symbol = excluded.symbol,
                 asked_from = MIN(asked_from, excluded.asked_from),
                 asked_to = MAX(asked_to, excluded.asked_to)",
            params![
                isin.as_str(),
                update.symbol,
                update.asked_from.to_string(),
                update.asked_to.to_string(),
            ],
        )?;
        for fetch in &update.fetches {
            insert_fetch(&tx, isin, fetch)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// When the list of shares was fetched, if it ever was.
    pub fn instruments_fetched_at(&self) -> Result<Option<Timestamp>, StoreError> {
        let sql = "SELECT fetched_at FROM instrument_list";
        Ok(self
            .db
            .query_row(sql, [], |row| parsed(row, 0))
            .optional()?)
    }

    pub fn instrument(&self, symbol: &str) -> Result<Option<Instrument>, StoreError> {
        let sql = "SELECT symbol, token, name FROM instrument WHERE symbol = ?1";
        let found = self.db.query_row(sql, [symbol], |row| {
            Ok(Instrument {
                symbol: row.get(0)?,
                token: row.get(1)?,
                name: row.get(2)?,
            })
        });
        Ok(found.optional()?)
    }

    pub fn replace_instruments(
        &mut self,
        shares: &[Instrument],
        fetched_at: Timestamp,
    ) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM instrument", [])?;
        {
            let mut add =
                tx.prepare("INSERT INTO instrument (symbol, token, name) VALUES (?1, ?2, ?3)")?;
            for share in shares {
                add.execute(params![share.symbol, share.token, share.name])?;
            }
        }
        tx.execute(
            "INSERT INTO instrument_list (id, fetched_at) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET fetched_at = excluded.fetched_at",
            [instant(fetched_at)],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn insert_fetch(tx: &Transaction, isin: &Isin, fetch: &PriceFetch) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO price_fetch (isin, source, first_day, last_day, sha256, byte_len, fetched_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            isin.as_str(),
            fetch.source.code(),
            fetch.first_day.to_string(),
            fetch.last_day.to_string(),
            fetch.sha256,
            i64::try_from(fetch.byte_len).unwrap_or(i64::MAX),
            instant(fetch.fetched_at),
        ],
    )?;
    let fetch_id = tx.last_insert_rowid();
    // A day that is already stored keeps its first source; the caller has
    // checked that its prices are the same.
    let mut add_bar = tx.prepare_cached(
        "INSERT INTO price_bar (isin, day, open, high, low, close, volume, fetch_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT (isin, day) DO NOTHING",
    )?;
    for bar in &fetch.bars {
        add_bar.execute(params![
            isin.as_str(),
            bar.day.to_string(),
            bar.open.to_string(),
            bar.high.to_string(),
            bar.low.to_string(),
            bar.close.to_string(),
            i64::try_from(bar.volume).unwrap_or(i64::MAX),
            fetch_id,
        ])?;
    }
    let mut add_held = tx.prepare_cached(
        "INSERT INTO held_bar (isin, day, reason, fetch_id) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (isin, day) DO NOTHING",
    )?;
    for held in &fetch.held {
        add_held.execute(params![
            isin.as_str(),
            held.day.to_string(),
            held.reason,
            fetch_id
        ])?;
    }
    Ok(())
}

/// Reads the first six columns.
fn bar(row: &Row) -> rusqlite::Result<DailyBar> {
    let volume: i64 = row.get(5)?;
    Ok(DailyBar {
        day: parsed(row, 0)?,
        open: parsed(row, 1)?,
        high: parsed(row, 2)?,
        low: parsed(row, 3)?,
        close: parsed(row, 4)?,
        volume: u64::try_from(volume)
            .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(5, volume))?,
    })
}
