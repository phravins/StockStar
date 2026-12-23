use std::collections::BTreeSet;

use jiff::{Timestamp, civil::Date};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use stockstar_core::{DailyBar, Disputed, HeldBar, Isin, PriceFetch, SourceKind};

use crate::{
    Store, StoreError,
    read::{parsed, parsed_or_null},
    write::instant,
};

/// What is known about a company's price history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceHistory {
    /// Every day from here to `asked_to` has been asked for.
    pub asked_from: Date,
    pub asked_to: Date,
    pub first: Option<DailyBar>,
    pub last: Option<DailyBar>,
    pub days: u32,
    /// When past prices were last found to be on a new scale, as after a bonus.
    pub rescaled_on: Option<Date>,
    pub held: Vec<HeldBar>,
    /// How many of the days had a price on BSE to compare with.
    pub compared_days: u32,
    pub disputed: Vec<Disputed>,
    /// Days between the first and the last price on which the market was open
    /// and this share has no price, usually because nobody traded it.
    pub missing_days: u32,
}

/// New prices for one company, saved together or not at all.
#[derive(Debug, Clone)]
pub struct PriceUpdate {
    pub asked_from: Date,
    pub asked_to: Date,
    pub fetches: Vec<PriceFetch>,
    /// Drops the stored history first. Used when the source has changed past
    /// prices, because old and new prices must not be mixed.
    pub replace: bool,
    /// The day on which the prices were found to be on a new scale, if they were.
    pub rescaled_on: Option<Date>,
    /// The days that had a price on BSE to compare with.
    pub compared: BTreeSet<Date>,
    pub disputed: Vec<Disputed>,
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
        let sql =
            "SELECT asked_from, asked_to, rescaled_on, COUNT(b.day), COUNT(NULLIF(b.compared, 0))
                   FROM price_history h LEFT JOIN price_bar b ON b.isin = h.isin
                   WHERE h.isin = ?1 GROUP BY h.isin";
        let history = self.db.query_row(sql, [isin.as_str()], |row| {
            Ok(PriceHistory {
                asked_from: parsed(row, 0)?,
                asked_to: parsed(row, 1)?,
                rescaled_on: parsed_or_null(row, 2)?,
                days: row.get(3)?,
                compared_days: row.get(4)?,
                first: None,
                last: None,
                held: Vec::new(),
                disputed: Vec::new(),
                missing_days: 0,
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
        let mut disputed = self.db.prepare_cached(
            "SELECT day, close, other_close FROM disputed_day WHERE isin = ?1 ORDER BY day",
        )?;
        let rows = disputed.query_map([isin.as_str()], |row| {
            Ok(Disputed {
                day: parsed(row, 0)?,
                close: parsed(row, 1)?,
                other_close: parsed(row, 2)?,
            })
        })?;
        history.disputed = rows.collect::<Result<_, _>>()?;
        if let (Some(first), Some(last)) = (&history.first, &history.last) {
            let (open, held) = self.count_market_days(isin, first.day, last.day)?;
            history.missing_days = open.saturating_sub(history.days + held);
        }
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

    /// Every stored day from `first` on, oldest first.
    pub fn prices_since(&self, isin: &Isin, first: Date) -> Result<Vec<DailyBar>, StoreError> {
        let mut statement = self.db.prepare_cached(
            "SELECT day, open, high, low, close, volume FROM price_bar
             WHERE isin = ?1 AND day >= ?2 ORDER BY day",
        )?;
        let rows = statement.query_map([isin.as_str(), &first.to_string()], bar)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn save_prices(&mut self, isin: &Isin, update: &PriceUpdate) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Outlives the history it was found in.
        let known: Option<Option<String>> = tx
            .query_row(
                "SELECT rescaled_on FROM price_history WHERE isin = ?1",
                [isin.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let rescaled_on = update
            .rescaled_on
            .map(|day| day.to_string())
            .or(known.flatten());
        if update.replace {
            // The fetches and prices go with it.
            tx.execute("DELETE FROM price_history WHERE isin = ?1", [isin.as_str()])?;
        }
        tx.execute(
            "INSERT INTO price_history (isin, asked_from, asked_to, rescaled_on)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (isin) DO UPDATE SET
                 asked_from = MIN(asked_from, excluded.asked_from),
                 asked_to = MAX(asked_to, excluded.asked_to),
                 rescaled_on = excluded.rescaled_on",
            params![
                isin.as_str(),
                update.asked_from.to_string(),
                update.asked_to.to_string(),
                rescaled_on,
            ],
        )?;
        for fetch in &update.fetches {
            insert_fetch(&tx, isin, fetch, &update.compared)?;
        }
        for day in &update.disputed {
            tx.execute(
                "INSERT INTO disputed_day (isin, day, close, other_close) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (isin, day) DO NOTHING",
                params![
                    isin.as_str(),
                    day.day.to_string(),
                    day.close.to_string(),
                    day.other_close.to_string()
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn insert_fetch(
    tx: &Transaction,
    isin: &Isin,
    fetch: &PriceFetch,
    compared: &BTreeSet<Date>,
) -> Result<(), StoreError> {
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
    // What was wrong with these days is judged again.
    for table in ["held_bar", "disputed_day"] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE isin = ?1 AND day BETWEEN ?2 AND ?3"),
            params![
                isin.as_str(),
                fetch.first_day.to_string(),
                fetch.last_day.to_string()
            ],
        )?;
    }
    // A day that is already stored keeps its first source; the caller has
    // checked that its prices are the same.
    let mut add_bar = tx.prepare_cached(
        "INSERT INTO price_bar (isin, day, open, high, low, close, volume, fetch_id, compared)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (isin, day) DO UPDATE SET compared = MAX(compared, excluded.compared)",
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
            compared.contains(&bar.day),
        ])?;
    }
    let mut remove = tx.prepare_cached("DELETE FROM price_bar WHERE isin = ?1 AND day = ?2")?;
    let mut add_held = tx.prepare_cached(
        "INSERT INTO held_bar (isin, day, reason, fetch_id) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (isin, day) DO NOTHING",
    )?;
    for held in &fetch.held {
        remove.execute([isin.as_str(), &held.day.to_string()])?;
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
