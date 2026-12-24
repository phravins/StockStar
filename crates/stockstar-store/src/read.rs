use std::{cmp::Reverse, error::Error, str::FromStr};

use jiff::{
    Timestamp,
    civil::{Date, Time},
};
use rusqlite::{Row, types::Type};
use stockstar_core::{
    AccountingStandard, Basis, EntityKind, Figure, FilingDate, HeldFact, IsinOrigin, NewerFiling,
    Period, ShareId, StoredFigure,
};

use crate::{Store, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanySummary {
    pub share: ShareId,
    pub name: String,
    pub symbol: Option<String>,
    /// Known only once results are imported.
    pub entity_kind: Option<EntityKind>,
    pub filings: u32,
    /// The end of the latest period that any filing covers.
    pub last_period_end: Option<Date>,
    pub newer: Option<NewerFiling>,
    /// The form of the last yearly results from the SEC, for example 10-K.
    pub yearly_form: Option<String>,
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
    /// The name of the form, if the source has one.
    pub form: Option<String>,
    pub sha256: String,
    pub fetched_at: Timestamp,
    pub figures: u32,
    pub held: Vec<HeldFact>,
}

impl Store {
    pub fn companies(&self) -> Result<Vec<CompanySummary>, StoreError> {
        self.query_companies(None, false)
    }

    /// Finds companies by exact ISIN or symbol, ignoring case. One symbol can
    /// match two ISINs when the ISIN changed after a share split, and it can be
    /// used both in India and in the United States.
    pub fn find_companies(&self, isin_or_symbol: &str) -> Result<Vec<CompanySummary>, StoreError> {
        self.query_companies(Some(isin_or_symbol.trim().to_ascii_uppercase()), false)
    }

    pub(crate) fn query_companies(
        &self,
        wanted: Option<String>,
        only_watched: bool,
    ) -> Result<Vec<CompanySummary>, StoreError> {
        let sql = "
            SELECT c.share, c.name, c.symbol, NULLIF(c.entity_kind, 'unknown'),
                COUNT(f.id), MAX(f.period_end), n.form, n.period_end, n.filed_date,
                (SELECT y.form FROM filing y WHERE y.share = c.share AND y.audited = 1
                     AND y.form IS NOT NULL ORDER BY y.period_end DESC, y.version LIMIT 1)
            FROM company c LEFT JOIN filing f ON f.share = c.share
            LEFT JOIN newer_filing n ON n.share = c.share
            WHERE (?1 IS NULL OR c.share = ?1 OR c.symbol = ?1)
                AND (NOT ?2 OR c.share IN (SELECT share FROM watched))
            GROUP BY c.share ORDER BY c.name, c.share";
        let mut statement = self.db.prepare_cached(sql)?;
        let rows = statement.query_map((wanted, only_watched), |row| {
            let form: Option<String> = row.get(6)?;
            let newer = match form {
                Some(form) => Some(NewerFiling {
                    form,
                    period_end: parsed(row, 7)?,
                    filed: parsed(row, 8)?,
                }),
                None => None,
            };
            Ok(CompanySummary {
                share: parsed(row, 0)?,
                name: row.get(1)?,
                symbol: row.get(2)?,
                entity_kind: parsed_or_null(row, 3)?,
                filings: row.get(4)?,
                last_period_end: parsed_or_null(row, 5)?,
                newer,
                yearly_form: row.get::<_, Option<String>>(9)?.map(|form| {
                    // A correction is due on no other day than what it corrects.
                    form.strip_suffix("/A").unwrap_or(&form).to_owned()
                }),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The figures in force for one company on one basis.
    ///
    /// Only the last version of each filing counts, and when several filings
    /// report the same period the most recently filed one wins. The SEC takes
    /// corrections that repeat only a part of the figures, so there an earlier
    /// version counts for the figures that a later one leaves out. With `as_of`,
    /// filings made after that date are ignored, which gives the figures as
    /// they were known then.
    pub fn figures(
        &self,
        share: &ShareId,
        basis: Basis,
        as_of: Option<Date>,
    ) -> Result<Vec<StoredFigure>, StoreError> {
        let sql = "
            WITH known AS (
                SELECT *, accession IS NOT NULL OR ROW_NUMBER() OVER (
                    PARTITION BY period_end
                    ORDER BY filed_date DESC, COALESCE(filed_time, '') DESC, version DESC
                ) = 1 AS counts
                FROM filing
                WHERE share = ?1 AND basis = ?2 AND (?3 IS NULL OR filed_date <= ?3)
            ), ranked AS (
                SELECT g.metric, g.period_start, g.period_end, g.value, g.currency, g.tag,
                    k.standard, k.audited, k.filed_date, k.filed_time, k.filed_origin, k.version,
                    k.isin_origin, COALESCE(k.accession, s.file_name), s.sha256, s.fetched_at,
                    LEAD(g.value) OVER newest AS before,
                    ROW_NUMBER() OVER newest AS place
                FROM figure g
                JOIN known k ON k.id = g.filing_id AND k.counts
                JOIN source_file s ON s.id = k.source_file_id
                WINDOW newest AS (
                    PARTITION BY g.metric, g.period_end, COALESCE(g.period_start, '')
                    ORDER BY k.filed_date DESC, COALESCE(k.filed_time, '') DESC,
                        k.version DESC, k.id DESC
                )
            )
            SELECT * FROM ranked WHERE place = 1";
        let mut statement = self.db.prepare_cached(sql)?;
        let as_of = as_of.map(|d| d.to_string());
        let rows = statement.query_map((share.as_str(), basis.code(), as_of), |row| {
            Ok(StoredFigure {
                figure: Figure {
                    metric: parsed(row, 0)?,
                    period: period(row, 1)?,
                    value: parsed(row, 3)?,
                    currency: parsed(row, 4)?,
                    tag: row.get(5)?,
                },
                before: parsed_or_null(row, 16)?,
                standard: parsed(row, 6)?,
                audited: row.get(7)?,
                filed: filing_date(row, 8)?,
                version: row.get(11)?,
                isin_origin: parsed(row, 12)?,
                file_name: row.get(13)?,
                sha256: row.get(14)?,
                fetched_at: parsed(row, 15)?,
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
    pub fn filings(&self, share: &ShareId) -> Result<Vec<StoredFiling>, StoreError> {
        let sql = "
            SELECT f.id, f.basis, f.standard, f.audited, f.period_start, f.period_end,
                f.filed_date, f.filed_time, f.filed_origin, f.version, f.isin_origin,
                COALESCE(f.accession, s.file_name), s.sha256, s.fetched_at,
                (SELECT COUNT(*) FROM figure g WHERE g.filing_id = f.id), f.form
            FROM filing f JOIN source_file s ON s.id = f.source_file_id
            WHERE f.share = ?1
            ORDER BY f.period_end DESC, f.basis, f.version DESC";
        let mut statement = self.db.prepare_cached(sql)?;
        let rows = statement.query_map([share.as_str()], |row| {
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
                form: row.get(15)?,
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

pub(crate) fn parsed_or_null<T>(row: &Row, index: usize) -> rusqlite::Result<Option<T>>
where
    T: FromStr<Err: Error + Send + Sync + 'static>,
{
    match row.get_ref(index)?.data_type() {
        Type::Null => Ok(None),
        _ => parsed(row, index).map(Some),
    }
}

/// Reads a start column and the end column after it.
pub(crate) fn period(row: &Row, start: usize) -> rusqlite::Result<Period> {
    let end: Date = parsed(row, start + 1)?;
    match parsed_or_null(row, start)? {
        None => Ok(Period::Instant(end)),
        Some(first) => Period::duration(first, end).map_err(|e| conversion_error(start, e)),
    }
}

/// Reads a date column, then the time and origin columns after it.
fn filing_date(row: &Row, date: usize) -> rusqlite::Result<FilingDate> {
    Ok(FilingDate {
        date: parsed(row, date)?,
        time: parsed_or_null::<Time>(row, date + 1)?,
        origin: parsed(row, date + 2)?,
    })
}
