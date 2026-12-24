//! Results from a data service, apart from the filings of the companies.

use std::cmp::Reverse;

use jiff::Timestamp;
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use rust_decimal::Decimal;
use stockstar_core::{
    AccountingStandard, Basis, CollectedResults, DateOrigin, EntityKind, Figure, FilingDate,
    HeldFact, IsinOrigin, ShareId, SourceKind, StoredFigure, to_india_time,
};

use crate::{
    Store, StoreError,
    read::{parsed, parsed_or_null, period},
    write::instant,
};

/// The last answer of a data service about a company.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResults {
    pub source: SourceKind,
    pub basis: Basis,
    pub entity_kind: EntityKind,
    /// What all shares cost on the day on which the service was asked.
    pub market_value: Option<Decimal>,
    /// What was asked for, in words.
    pub name: String,
    pub sha256: String,
    pub fetched_at: Timestamp,
    /// The latest period first, as for filings.
    pub figures: Vec<StoredFigure>,
    pub held: Vec<HeldFact>,
}

impl Store {
    /// Stores the results of a company, which has to be stored already, in place
    /// of the ones before.
    pub fn save_collected(&mut self, results: &CollectedResults) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let share = results.share.as_str();
        // The figures go with it.
        tx.execute("DELETE FROM collected WHERE share = ?1", [share])?;
        let source = &results.source;
        tx.execute(
            "INSERT INTO collected (share, source, basis, entity_kind, market_value, name, sha256,
                 byte_len, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                share,
                source.kind.code(),
                results.basis.code(),
                results.entity_kind.code(),
                results.market_value.map(|value| value.to_string()),
                source.file_name,
                source.sha256,
                i64::try_from(source.byte_len).unwrap_or(i64::MAX),
                instant(source.fetched_at),
            ],
        )?;
        for figure in &results.figures {
            tx.prepare_cached(
                "INSERT INTO collected_figure (share, metric, period_start, period_end, value,
                     currency, tag)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?
            .execute(params![
                share,
                figure.metric.code(),
                figure.period.start().map(|day| day.to_string()),
                figure.period.end().to_string(),
                figure.value.to_string(),
                figure.currency.as_str(),
                figure.tag,
            ])?;
        }
        for held in &results.held {
            tx.prepare_cached(
                "INSERT INTO collected_held (share, metric, tag, reason) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![share, held.metric.code(), held.tag, held.reason])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The results that a data service gave for a company, if there are any.
    pub fn collected(&self, share: &ShareId) -> Result<Option<StoredResults>, StoreError> {
        let sql = "SELECT source, basis, entity_kind, market_value, name, sha256, fetched_at
                   FROM collected WHERE share = ?1";
        let found = self
            .db
            .prepare_cached(sql)?
            .query_row([share.as_str()], |row| {
                Ok(StoredResults {
                    source: parsed(row, 0)?,
                    basis: parsed(row, 1)?,
                    entity_kind: parsed(row, 2)?,
                    market_value: parsed_or_null(row, 3)?,
                    name: row.get(4)?,
                    sha256: row.get(5)?,
                    fetched_at: parsed(row, 6)?,
                    figures: Vec::new(),
                    held: Vec::new(),
                })
            });
        let Some(mut found) = found.optional()? else {
            return Ok(None);
        };
        let filed = FilingDate {
            date: to_india_time(found.fetched_at).date(),
            time: None,
            origin: DateOrigin::Fetched,
        };
        let mut figures = self.db.prepare_cached(
            "SELECT metric, period_start, period_end, value, currency, tag
             FROM collected_figure WHERE share = ?1",
        )?;
        let rows = figures.query_map([share.as_str()], |row| {
            Ok(StoredFigure {
                figure: Figure {
                    metric: parsed(row, 0)?,
                    period: period(row, 1)?,
                    value: parsed(row, 3)?,
                    currency: parsed(row, 4)?,
                    tag: row.get(5)?,
                },
                before: None,
                standard: AccountingStandard::Unstated,
                audited: None,
                filed,
                isin_origin: IsinOrigin::Service,
                version: 1,
                file_name: format!("{} {}", found.source, found.name),
                sha256: found.sha256.clone(),
                fetched_at: found.fetched_at,
            })
        })?;
        found.figures = rows.collect::<Result<_, _>>()?;
        found.figures.sort_by_key(|stored| {
            let period = stored.figure.period;
            let metric = stored.figure.metric;
            (Reverse(period.end()), Reverse(period.start()), metric)
        });
        let mut held = self.db.prepare_cached(
            "SELECT metric, tag, reason FROM collected_held WHERE share = ?1 ORDER BY id",
        )?;
        let rows = held.query_map([share.as_str()], |row| {
            Ok(HeldFact {
                metric: parsed(row, 0)?,
                tag: row.get(1)?,
                reason: row.get(2)?,
            })
        })?;
        found.held = rows.collect::<Result<_, _>>()?;
        Ok(Some(found))
    }

    /// Notes that a service was asked about a company, whatever it said. A
    /// company that is not stored is not remembered.
    pub fn note_question(&mut self, share: &ShareId, at: Timestamp) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT OR REPLACE INTO service_question (share, asked_at)
             SELECT share, ?2 FROM company WHERE share = ?1",
            [share.as_str(), &instant(at)],
        )?;
        Ok(())
    }

    /// When a service was asked about a company last.
    pub fn asked_at(&self, share: &ShareId) -> Result<Option<Timestamp>, StoreError> {
        let sql = "SELECT asked_at FROM service_question WHERE share = ?1";
        let mut statement = self.db.prepare_cached(sql)?;
        let found = statement.query_row([share.as_str()], |row| parsed(row, 0));
        Ok(found.optional()?)
    }

    /// Notes until when a service takes no more requests.
    pub fn pause(&mut self, source: SourceKind, until: Timestamp) -> Result<(), StoreError> {
        self.db.execute(
            "INSERT OR REPLACE INTO service_pause (source, until) VALUES (?1, ?2)",
            [source.code(), &instant(until)],
        )?;
        Ok(())
    }

    /// Forgets a pause, as after a new key.
    pub fn end_pause(&mut self, source: SourceKind) -> Result<(), StoreError> {
        let sql = "DELETE FROM service_pause WHERE source = ?1";
        self.db.execute(sql, [source.code()])?;
        Ok(())
    }

    /// Until when a service takes no more requests, if that is after `now`.
    pub fn paused_until(
        &self,
        source: SourceKind,
        now: Timestamp,
    ) -> Result<Option<Timestamp>, StoreError> {
        let sql = "SELECT until FROM service_pause WHERE source = ?1";
        let mut statement = self.db.prepare_cached(sql)?;
        let found = statement.query_row([source.code()], |row| parsed(row, 0));
        Ok(found.optional()?.filter(|until: &Timestamp| *until > now))
    }
}
