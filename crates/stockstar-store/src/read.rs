use std::{cmp::Reverse, error::Error, str::FromStr};

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use rusqlite::{Row, types::Type};
use stockstar_core::{
    AccountingStandard, Basis, EntityKind, Figure, FilingDate, HeldFact, Isin, IsinOrigin, Period,
};

use crate::{Store, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanySummary {
    pub isin: Isin,
    pub name: String,
    pub symbol: Option<String>,
    pub entity_kind: EntityKind,
    pub filings: u32,
    /// The end of the latest period that any filing covers.
    pub last_period_end: NaiveDate,
}

/// A figure together with everything needed to trace it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFigure {
    pub figure: Figure,
    pub standard: AccountingStandard,
    pub audited: Option<bool>,
    pub filed: FilingDate,
    pub version: u32,
    pub file_name: String,
    pub sha256: String,
    pub fetched_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFiling {
    pub basis: Basis,
    pub standard: AccountingStandard,
    pub audited: Option<bool>,
    pub period: Period,
    pub version: u32,
    pub filed: FilingDate,
    pub isin_origin: IsinOrigin,
    pub file_name: String,
    pub sha256: String,
    pub fetched_at: DateTime<Utc>,
    pub figures: u32,
    pub held: Vec<HeldFact>,
}

impl Store {
    pub fn companies(&self) -> Result<Vec<CompanySummary>, StoreError> {
        self.query_companies(None)
    }

    /// Finds companies by exact ISIN or symbol, ignoring case. One symbol can
    /// match two ISINs when the ISIN changed after a share split.
    pub fn find_companies(&self, isin_or_symbol: &str) -> Result<Vec<CompanySummary>, StoreError> {
        self.query_companies(Some(isin_or_symbol.trim().to_ascii_uppercase()))
    }

    fn query_companies(&self, wanted: Option<String>) -> Result<Vec<CompanySummary>, StoreError> {
        let sql = "
            SELECT c.isin, c.name, c.symbol, c.entity_kind, COUNT(*), MAX(f.period_end)
            FROM company c JOIN filing f ON f.isin = c.isin
            WHERE ?1 IS NULL OR c.isin = ?1 OR c.symbol = ?1
            GROUP BY c.isin ORDER BY c.name, c.isin";
        let mut statement = self.db.prepare_cached(sql)?;
        let rows = statement.query_map([wanted], |row| {
            Ok(CompanySummary {
                isin: parsed(row, 0)?,
                name: row.get(1)?,
                symbol: row.get(2)?,
                entity_kind: parsed(row, 3)?,
                filings: row.get(4)?,
                last_period_end: parsed(row, 5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The figures in force for one company on one basis.
    ///
    /// Only the last version of each filing counts, and when several filings
    /// report the same period the most recently filed one wins. With `as_of`,
    /// filings made after that date are ignored, which gives the figures as
    /// they were known then.
    pub fn figures(
        &self,
        isin: &Isin,
        basis: Basis,
        as_of: Option<NaiveDate>,
    ) -> Result<Vec<StoredFigure>, StoreError> {
        let sql = "
            WITH known AS (
                SELECT *, ROW_NUMBER() OVER (
                    PARTITION BY period_end
                    ORDER BY filed_date DESC, COALESCE(filed_time, '') DESC, version DESC
                ) AS place
                FROM filing
                WHERE isin = ?1 AND basis = ?2 AND (?3 IS NULL OR filed_date <= ?3)
            ), ranked AS (
                SELECT g.metric, g.period_start, g.period_end, g.value, g.currency, g.tag,
                    k.standard, k.audited, k.filed_date, k.filed_time, k.filed_origin, k.version,
                    s.file_name, s.sha256, s.fetched_at,
                    ROW_NUMBER() OVER (
                        PARTITION BY g.metric, g.period_end, COALESCE(g.period_start, '')
                        ORDER BY k.filed_date DESC, COALESCE(k.filed_time, '') DESC, k.id DESC
                    ) AS place
                FROM figure g
                JOIN known k ON k.id = g.filing_id AND k.place = 1
                JOIN source_file s ON s.id = k.source_file_id
            )
            SELECT * FROM ranked WHERE place = 1";
        let mut statement = self.db.prepare_cached(sql)?;
        let as_of = as_of.map(|d| d.to_string());
        let rows = statement.query_map((isin.as_str(), basis.code(), as_of), |row| {
            Ok(StoredFigure {
                figure: Figure {
                    metric: parsed(row, 0)?,
                    period: period(row, 1)?,
                    value: parsed(row, 3)?,
                    currency: parsed(row, 4)?,
                    tag: row.get(5)?,
                },
                standard: parsed(row, 6)?,
                audited: row.get(7)?,
                filed: filing_date(row, 8)?,
                version: row.get(11)?,
                file_name: row.get(12)?,
                sha256: row.get(13)?,
                fetched_at: parsed(row, 14)?,
            })
        })?;
        let mut figures: Vec<StoredFigure> = rows.collect::<Result<_, _>>()?;
        // Latest period first, then the order of the printed statements.
        figures.sort_by_key(|f| {
            let period = f.figure.period;
            (
                Reverse(period.end()),
                Reverse(period.start()),
                f.figure.metric,
            )
        });
        Ok(figures)
    }

    /// Every stored filing of a company, including replaced versions.
    pub fn filings(&self, isin: &Isin) -> Result<Vec<StoredFiling>, StoreError> {
        let sql = "
            SELECT f.id, f.basis, f.standard, f.audited, f.period_start, f.period_end,
                f.filed_date, f.filed_time, f.filed_origin, f.version, f.isin_origin,
                s.file_name, s.sha256, s.fetched_at,
                (SELECT COUNT(*) FROM figure g WHERE g.filing_id = f.id)
            FROM filing f JOIN source_file s ON s.id = f.source_file_id
            WHERE f.isin = ?1
            ORDER BY f.period_end DESC, f.basis, f.version DESC";
        let mut statement = self.db.prepare_cached(sql)?;
        let rows = statement.query_map([isin.as_str()], |row| {
            let id: i64 = row.get(0)?;
            let filing = StoredFiling {
                basis: parsed(row, 1)?,
                standard: parsed(row, 2)?,
                audited: row.get(3)?,
                period: period(row, 4)?,
                filed: filing_date(row, 6)?,
                version: row.get(9)?,
                isin_origin: parsed(row, 10)?,
                file_name: row.get(11)?,
                sha256: row.get(12)?,
                fetched_at: parsed(row, 13)?,
                figures: row.get(14)?,
                held: Vec::new(),
            };
            Ok((id, filing))
        })?;
        let mut held = self.db.prepare_cached(
            "SELECT metric, tag, reason FROM held_fact WHERE filing_id = ?1 ORDER BY id",
        )?;
        rows.map(|row| {
            let (id, mut filing) = row?;
            let facts = held.query_map([id], |row| {
                Ok(HeldFact {
                    metric: parsed(row, 0)?,
                    tag: row.get(1)?,
                    reason: row.get(2)?,
                })
            })?;
            filing.held = facts.collect::<Result<_, _>>()?;
            Ok(filing)
        })
        .collect()
    }
}

/// Reads a text column into a typed value; a value that does not parse is an
/// error rather than a blank.
pub(crate) fn parsed<T>(row: &Row, index: usize) -> rusqlite::Result<T>
where
    T: FromStr<Err: Error + Send + Sync + 'static>,
{
    let text: String = row.get(index)?;
    text.parse().map_err(|error| conversion_error(index, error))
}

fn conversion_error(index: usize, error: impl Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(error))
}

fn parsed_or_null<T>(row: &Row, index: usize) -> rusqlite::Result<Option<T>>
where
    T: FromStr<Err: Error + Send + Sync + 'static>,
{
    match row.get_ref(index)?.data_type() {
        Type::Null => Ok(None),
        _ => parsed(row, index).map(Some),
    }
}

/// Reads a start column and the end column after it.
fn period(row: &Row, start: usize) -> rusqlite::Result<Period> {
    let end: NaiveDate = parsed(row, start + 1)?;
    match parsed_or_null(row, start)? {
        None => Ok(Period::Instant(end)),
        Some(first) => Period::duration(first, end).map_err(|e| conversion_error(start, e)),
    }
}

/// Reads a date column, then the time and origin columns after it.
fn filing_date(row: &Row, date: usize) -> rusqlite::Result<FilingDate> {
    Ok(FilingDate {
        date: parsed(row, date)?,
        time: parsed_or_null::<NaiveTime>(row, date + 1)?,
        origin: parsed(row, date + 2)?,
    })
}
