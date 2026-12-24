use std::collections::BTreeMap;

use jiff::{Timestamp, civil::Date};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use rust_decimal::Decimal;
use stockstar_core::{DailyBar, Disputed, HeldBar, Market, PriceFetch, ShareId, SourceKind};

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
    /// The day from which prices are still wanted, if the source did not give
    /// all of them.
    pub wanted_from: Option<Date>,
    pub first: Option<DailyBar>,
    pub last: Option<DailyBar>,
    /// Where the last price came from.
    pub source: Option<SourceKind>,
    pub days: u32,
    /// When past prices were last found to be on a new scale, as after a bonus.
    pub rescaled_on: Option<Date>,
    pub held: Vec<HeldBar>,
    /// How many of the days had a price of a second source to compare with: BSE
    /// in India, and DoltHub in the United States.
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
    /// The day from which prices are still wanted, if the source did not give
    /// all of them.
    pub wanted_from: Option<Date>,
    pub fetches: Vec<PriceFetch>,
    /// Drops the stored history first. Used when the source has changed past
    /// prices, because old and new prices must not be mixed.
    pub replace: bool,
    /// The day on which the prices were found to be on a new scale, if they were.
    pub rescaled_on: Option<Date>,
    /// The closes of the second source, for the days on which they can be
    /// compared: those on BSE in India.
    pub other_closes: BTreeMap<Date, Decimal>,
    pub disputed: Vec<Disputed>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBar {
    pub bar: DailyBar,
    /// The close of the second source, if it has one for this day.
    pub other_close: Option<Decimal>,
    pub source: SourceKind,
    pub fetched_at: Timestamp,
    pub sha256: String,
}

impl Store {
    pub fn price_history(&self, share: &ShareId) -> Result<Option<PriceHistory>, StoreError> {
        let sql = "SELECT asked_from, asked_to, rescaled_on, COUNT(b.day), COUNT(b.other_close),
                       wanted_from
                   FROM price_history h LEFT JOIN price_bar b ON b.share = h.share
                   WHERE h.share = ?1 GROUP BY h.share";
        let history = self.db.query_row(sql, [share.as_str()], |row| {
            Ok(PriceHistory {
                asked_from: parsed(row, 0)?,
                asked_to: parsed(row, 1)?,
                rescaled_on: parsed_or_null(row, 2)?,
                days: row.get(3)?,
                compared_days: row.get(4)?,
                wanted_from: parsed_or_null(row, 5)?,
                source: None,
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
        history.first = self.edge_bar(share, "ASC")?;
        history.last = self.edge_bar(share, "DESC")?;
        let mut held = self
            .db
            .prepare_cached("SELECT day, reason FROM held_bar WHERE share = ?1 ORDER BY day")?;
        let rows = held.query_map([share.as_str()], |row| {
            Ok(HeldBar {
                day: parsed(row, 0)?,
                reason: row.get(1)?,
            })
        })?;
        history.held = rows.collect::<Result<_, _>>()?;
        let mut disputed = self.db.prepare_cached(
            "SELECT day, close, other_close FROM disputed_day WHERE share = ?1 ORDER BY day",
        )?;
        let rows = disputed.query_map([share.as_str()], |row| {
            Ok(Disputed {
                day: parsed(row, 0)?,
                close: parsed(row, 1)?,
                other_close: parsed(row, 2)?,
            })
        })?;
        history.disputed = rows.collect::<Result<_, _>>()?;
        let last_source = "SELECT f.source FROM price_bar b JOIN price_fetch f ON f.id = b.fetch_id
                           WHERE b.share = ?1 ORDER BY b.day DESC LIMIT 1";
        let mut last_source = self.db.prepare_cached(last_source)?;
        history.source = last_source
            .query_row([share.as_str()], |row| parsed(row, 0))
            .optional()?;
        // Only the trading days of India are stored.
        if share.market() == Market::India
            && let (Some(first), Some(last)) = (&history.first, &history.last)
        {
            let (open, held) = self.count_market_days(share, first.day, last.day)?;
            history.missing_days = open.saturating_sub(history.days + held);
        }
        Ok(Some(history))
    }

    fn edge_bar(
        &self,
        share: &ShareId,
        order: &'static str,
    ) -> Result<Option<DailyBar>, StoreError> {
        let sql = format!(
            "SELECT day, open, high, low, close, volume FROM price_bar
             WHERE share = ?1 ORDER BY day {order} LIMIT 1"
        );
        let mut statement = self.db.prepare_cached(&sql)?;
        Ok(statement.query_row([share.as_str()], bar).optional()?)
    }

    /// The most recent `limit` days, oldest first.
    pub fn latest_prices(&self, share: &ShareId, limit: u32) -> Result<Vec<StoredBar>, StoreError> {
        let mut statement = self.db.prepare_cached(
            "SELECT b.day, b.open, b.high, b.low, b.close, b.volume, f.source, f.fetched_at,
                 f.sha256, b.other_close
             FROM price_bar b JOIN price_fetch f ON f.id = b.fetch_id
             WHERE b.share = ?1 ORDER BY b.day DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![share.as_str(), limit], |row| {
            Ok(StoredBar {
                bar: bar(row)?,
                source: parsed(row, 6)?,
                fetched_at: parsed(row, 7)?,
                sha256: row.get(8)?,
                other_close: parsed_or_null(row, 9)?,
            })
        })?;
        let mut bars: Vec<StoredBar> = rows.collect::<Result<_, _>>()?;
        bars.reverse();
        Ok(bars)
    }

    /// The closes of the second source.
    pub fn other_closes(&self, share: &ShareId) -> Result<BTreeMap<Date, Decimal>, StoreError> {
        let mut statement = self.db.prepare_cached(
            "SELECT day, other_close FROM price_bar
             WHERE share = ?1 AND other_close IS NOT NULL",
        )?;
        let rows = statement.query_map([share.as_str()], |row| {
            Ok((parsed(row, 0)?, parsed(row, 1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every stored day from `first` on, oldest first.
    pub fn prices_since(&self, share: &ShareId, first: Date) -> Result<Vec<DailyBar>, StoreError> {
        let mut statement = self.db.prepare_cached(
            "SELECT day, open, high, low, close, volume FROM price_bar
             WHERE share = ?1 AND day >= ?2 ORDER BY day",
        )?;
        let rows = statement.query_map([share.as_str(), &first.to_string()], bar)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Stores what a second source says about the stored days from the first to
    /// the last one, in place of what it said before.
    pub fn save_comparison(
        &mut self,
        share: &ShareId,
        (first, last): (Date, Date),
        closes: &BTreeMap<Date, Decimal>,
        disputed: &[Disputed],
    ) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let range = [share.as_str(), &first.to_string(), &last.to_string()];
        tx.execute(
            "DELETE FROM disputed_day WHERE share = ?1 AND day BETWEEN ?2 AND ?3",
            range,
        )?;
        for (day, close) in closes {
            tx.prepare_cached(
                "UPDATE price_bar SET other_close = ?3 WHERE share = ?1 AND day = ?2",
            )?
            .execute([share.as_str(), &day.to_string(), &close.to_string()])?;
        }
        insert_disputed(&tx, share, disputed)?;
        tx.commit()?;
        Ok(())
    }

    /// The last day that was compared with a second source.
    pub fn compared_to(&self, share: &ShareId) -> Result<Option<Date>, StoreError> {
        let sql = "SELECT MAX(day) FROM price_bar WHERE share = ?1 AND other_close IS NOT NULL";
        let mut statement = self.db.prepare_cached(sql)?;
        Ok(statement.query_row([share.as_str()], |row| parsed_or_null(row, 0))?)
    }

    pub fn save_prices(&mut self, share: &ShareId, update: &PriceUpdate) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Outlives the history it was found in.
        let known: Option<Option<String>> = tx
            .query_row(
                "SELECT rescaled_on FROM price_history WHERE share = ?1",
                [share.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        // Older prices can come later, and with them an older split.
        let found = update.rescaled_on.map(|day| day.to_string());
        let rescaled_on = found.max(known.flatten());
        if update.replace {
            // The fetches and prices go with it.
            tx.execute(
                "DELETE FROM price_history WHERE share = ?1",
                [share.as_str()],
            )?;
        }
        tx.execute(
            "INSERT INTO price_history (share, asked_from, asked_to, rescaled_on, wanted_from)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (share) DO UPDATE SET
                 asked_from = MIN(asked_from, excluded.asked_from),
                 asked_to = MAX(asked_to, excluded.asked_to),
                 rescaled_on = excluded.rescaled_on,
                 wanted_from = excluded.wanted_from",
            params![
                share.as_str(),
                update.asked_from.to_string(),
                update.asked_to.to_string(),
                rescaled_on,
                update.wanted_from.map(|day| day.to_string()),
            ],
        )?;
        for fetch in &update.fetches {
            insert_fetch(&tx, share, fetch, &update.other_closes)?;
        }
        insert_disputed(&tx, share, &update.disputed)?;
        tx.commit()?;
        Ok(())
    }
}

fn insert_disputed(
    tx: &Transaction,
    share: &ShareId,
    disputed: &[Disputed],
) -> Result<(), StoreError> {
    for day in disputed {
        tx.execute(
            "INSERT INTO disputed_day (share, day, close, other_close) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (share, day) DO NOTHING",
            params![
                share.as_str(),
                day.day.to_string(),
                day.close.to_string(),
                day.other_close.to_string()
            ],
        )?;
    }
    Ok(())
}

fn insert_fetch(
    tx: &Transaction,
    share: &ShareId,
    fetch: &PriceFetch,
    other_closes: &BTreeMap<Date, Decimal>,
) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO price_fetch (share, source, first_day, last_day, sha256, byte_len, fetched_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            share.as_str(),
            fetch.source.code(),
            fetch.first_day.to_string(),
            fetch.last_day.to_string(),
            fetch.sha256,
            i64::try_from(fetch.byte_len).unwrap_or(i64::MAX),
            instant(fetch.fetched_at),
        ],
    )?;
    let fetch_id = tx.last_insert_rowid();
    // What was wrong with these days is judged again. A second source for the
    // United States is asked on its own, later.
    let tables = match share.market() {
        Market::India => &["held_bar", "disputed_day"][..],
        Market::UnitedStates => &["held_bar"],
    };
    for table in tables {
        tx.execute(
            &format!("DELETE FROM {table} WHERE share = ?1 AND day BETWEEN ?2 AND ?3"),
            params![
                share.as_str(),
                fetch.first_day.to_string(),
                fetch.last_day.to_string()
            ],
        )?;
    }
    // A day that is already stored keeps its first source; the caller has
    // checked that its prices are the same.
    let mut add_bar = tx.prepare_cached(
        "INSERT INTO price_bar (share, day, open, high, low, close, volume, fetch_id, other_close)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (share, day) DO UPDATE SET
             other_close = COALESCE(excluded.other_close, other_close)",
    )?;
    for bar in &fetch.bars {
        add_bar.execute(params![
            share.as_str(),
            bar.day.to_string(),
            bar.open.to_string(),
            bar.high.to_string(),
            bar.low.to_string(),
            bar.close.to_string(),
            i64::try_from(bar.volume).unwrap_or(i64::MAX),
            fetch_id,
            other_closes.get(&bar.day).map(Decimal::to_string),
        ])?;
    }
    let mut remove = tx.prepare_cached("DELETE FROM price_bar WHERE share = ?1 AND day = ?2")?;
    let mut add_held = tx.prepare_cached(
        "INSERT INTO held_bar (share, day, reason, fetch_id) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (share, day) DO NOTHING",
    )?;
    for held in &fetch.held {
        remove.execute([share.as_str(), &held.day.to_string()])?;
        add_held.execute(params![
            share.as_str(),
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
