use std::collections::HashSet;

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use stockstar_core::{FilingRecord, IsinOrigin, NewerFiling, ShareId, SourceRecord};

use crate::{Store, StoreError, listings::KIND_UNKNOWN, read::parsed};

/// What happened to a filing that was given to the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    Stored {
        version: u32,
    },
    /// The same file, byte for byte, was read again in place of the first time.
    Replaced {
        version: u32,
    },
    /// The same file is already there, so nothing was changed.
    AlreadyStored {
        share: ShareId,
        version: u32,
    },
}

struct Existing {
    source_file_id: i64,
    share: ShareId,
    basis: String,
    period_end: String,
    version: u32,
}

impl Store {
    /// Stores a filing with all its figures, or nothing at all. With `replace`,
    /// a file that is already stored is read again, which is how a wrong ISIN
    /// or layout is corrected.
    pub fn save_filing(
        &mut self,
        filing: &FilingRecord,
        replace: bool,
    ) -> Result<Saved, StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing = find_by_hash(&tx, &filing.source.sha256)?;
        if let (Some(found), false) = (&existing, replace) {
            return Ok(Saved::AlreadyStored {
                share: found.share.clone(),
                version: found.version,
            });
        }
        if let Some(found) = &existing {
            // The filing, its figures and its held facts go with the file.
            tx.execute(
                "DELETE FROM source_file WHERE id = ?1",
                [found.source_file_id],
            )?;
        }
        let current;
        let filing = match current_isin(&tx, &filing.share)? {
            None => filing,
            Some(share) => {
                current = FilingRecord {
                    share,
                    isin_origin: IsinOrigin::Former,
                    ..filing.clone()
                };
                &current
            }
        };
        refuse_symbol_clash(&tx, filing)?;

        let period_end = filing.period.end().to_string();
        let same_place = existing.as_ref().filter(|found| {
            found.share == filing.share
                && found.basis == filing.basis.code()
                && found.period_end == period_end
        });
        let version = match same_place {
            Some(found) => found.version,
            None => next_version(&tx, filing, &period_end)?,
        };
        add_company(&tx, filing)?;
        // Nobody imports the results of a company without an interest in it.
        tx.execute(
            "INSERT INTO watched (share) VALUES (?1) ON CONFLICT DO NOTHING",
            [filing.share.as_str()],
        )?;
        let source_file_id = insert_source(&tx, &filing.source)?;
        let filing_id = insert(&tx, filing, source_file_id, &period_end, version)?;
        refresh_company(&tx, filing, filing_id)?;
        if let Some(found) = &existing {
            remove_if_unused(&tx, &found.share)?;
        }
        tx.commit()?;
        Ok(match existing {
            Some(_) => Saved::Replaced { version },
            None => Saved::Stored { version },
        })
    }

    /// Replaces the filings of one company with the ones from a single file that
    /// holds all of them, and tells how many were not there before. All filings
    /// must be of the same share. `newer` are results that the file lacks.
    pub fn replace_filings(
        &mut self,
        filings: &[FilingRecord],
        newer: Option<&NewerFiling>,
    ) -> Result<usize, StoreError> {
        let Some(first) = filings.first() else {
            return Ok(0);
        };
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let share = first.share.as_str();
        let known: HashSet<Option<String>> = tx
            .prepare_cached("SELECT accession FROM filing WHERE share = ?1")?
            .query_map([share], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        // The filings and their figures go with the file.
        tx.execute(
            "DELETE FROM source_file WHERE id IN (SELECT source_file_id FROM filing WHERE share = ?1)",
            [share],
        )?;
        add_company(&tx, first)?;
        let source_file_id = insert_source(&tx, &first.source)?;
        let mut in_order: Vec<&FilingRecord> = filings.iter().collect();
        in_order.sort_by_key(|filing| (filing.filed.date, &filing.accession));
        for filing in in_order {
            let period_end = filing.period.end().to_string();
            let version = next_version(&tx, filing, &period_end)?;
            let filing_id = insert(&tx, filing, source_file_id, &period_end, version)?;
            refresh_company(&tx, filing, filing_id)?;
        }
        tx.execute("DELETE FROM newer_filing WHERE share = ?1", [share])?;
        if let Some(newer) = newer {
            let (end, filed) = (newer.period_end.to_string(), newer.filed.to_string());
            tx.execute(
                "INSERT INTO newer_filing (share, form, period_end, filed_date)
                 VALUES (?1, ?2, ?3, ?4)",
                params![share, newer.form, end, filed],
            )?;
        }
        tx.commit()?;
        let new = filings
            .iter()
            .filter(|filing| !known.contains(&filing.accession));
        Ok(new.count())
    }
}

fn find_by_hash(tx: &Transaction, sha256: &str) -> Result<Option<Existing>, StoreError> {
    let sql = "SELECT s.id, f.share, f.basis, f.period_end, f.version
               FROM source_file s JOIN filing f ON f.source_file_id = s.id
               WHERE s.sha256 = ?1";
    let found = tx.query_row(sql, [sha256], |row| {
        Ok(Existing {
            source_file_id: row.get(0)?,
            share: parsed(row, 1)?,
            basis: row.get(2)?,
            period_end: row.get(3)?,
            version: row.get(4)?,
        })
    });
    Ok(found.optional()?)
}

/// The ISIN that a share has now, if the list of shares shows that it is not
/// this one any more.
fn current_isin(tx: &Transaction, share: &ShareId) -> Result<Option<ShareId>, StoreError> {
    if share.isin().is_none() {
        return Ok(None);
    }
    let sql = "SELECT share FROM listing WHERE substr(share, 1, 9) = ?1";
    let line = &share.as_str()[..9];
    let listed: Vec<ShareId> = tx
        .prepare_cached(sql)?
        .query_map([line], |row| parsed(row, 0))?
        .collect::<Result<_, _>>()?;
    Ok(match <[ShareId; 1]>::try_from(listed) {
        Ok([listed]) if listed != *share => Some(listed),
        _ => None,
    })
}

/// Moves the filings of shares that have a new ISIN, as after a split, to that
/// ISIN. Their prices go, because they are on the old scale.
pub(crate) fn follow_new_isins(tx: &Transaction) -> Result<(), StoreError> {
    let gone: Vec<ShareId> = tx
        .prepare_cached("SELECT share FROM company WHERE share NOT IN (SELECT share FROM listing)")?
        .query_map([], |row| parsed(row, 0))?
        .collect::<Result<_, _>>()?;
    for old in gone {
        let Some(new) = current_isin(tx, &old)? else {
            continue;
        };
        let both = [old.as_str(), new.as_str()];
        tx.execute(
            "INSERT INTO company (share, name, symbol, entity_kind)
             SELECT ?2, name, symbol, entity_kind FROM company WHERE share = ?1
             ON CONFLICT (share) DO UPDATE SET entity_kind = excluded.entity_kind
             WHERE company.entity_kind = 'unknown'",
            both,
        )?;
        // A period that is stored under both ISINs keeps both filings, as two
        // versions.
        tx.execute(
            "UPDATE filing SET share = ?2, isin_origin = 'former',
                 version = version + COALESCE((
                     SELECT MAX(n.version) FROM filing n
                     WHERE n.share = ?2 AND n.basis = filing.basis
                         AND n.period_end = filing.period_end), 0)
             WHERE share = ?1",
            both,
        )?;
        tx.execute(
            "INSERT INTO watched SELECT ?2 FROM watched WHERE share = ?1
             ON CONFLICT DO NOTHING",
            both,
        )?;
        tx.execute("DELETE FROM company WHERE share = ?1", [old.as_str()])?;
    }
    Ok(())
}

/// Removes a company that no filing refers to any more, with its prices. A
/// share that is on the list of an exchange stays, with the name it has there. This runs
/// after the new filing is stored, so that reading a company's only file again
/// does not cost it its price history.
fn remove_if_unused(tx: &Transaction, share: &ShareId) -> Result<(), StoreError> {
    let unused = "company.share = ?1
         AND NOT EXISTS (SELECT 1 FROM filing WHERE filing.share = company.share)";
    tx.execute(
        &format!(
            "UPDATE company SET name = l.name, symbol = l.symbol, entity_kind = ?2
             FROM listing l WHERE l.share = company.share AND {unused}"
        ),
        [share.as_str(), KIND_UNKNOWN],
    )?;
    tx.execute(
        &format!("DELETE FROM company WHERE {unused} AND entity_kind <> ?2"),
        [share.as_str(), KIND_UNKNOWN],
    )?;
    Ok(())
}

/// Catches a mistyped ISIN. When the file states the ISIN itself it is
/// believed, because an ISIN can change, for example after a share split.
fn refuse_symbol_clash(tx: &Transaction, filing: &FilingRecord) -> Result<(), StoreError> {
    let (IsinOrigin::User, Some(symbol)) = (filing.isin_origin, &filing.symbol) else {
        return Ok(());
    };
    let known: Vec<ShareId> = tx
        .prepare_cached(
            "SELECT share FROM company c WHERE symbol = ?1 AND share NOT LIKE 'US:%'
             AND EXISTS (SELECT 1 FROM filing f WHERE f.share = c.share)",
        )?
        .query_map([symbol], |row| parsed(row, 0))?
        .collect::<Result<_, _>>()?;
    match known.first() {
        Some(stored) if !known.contains(&filing.share) => Err(StoreError::SymbolHasOtherIsin {
            symbol: symbol.clone(),
            stored: stored.clone(),
            given: filing.share.clone(),
        }),
        _ => Ok(()),
    }
}

fn next_version(
    tx: &Transaction,
    filing: &FilingRecord,
    period_end: &str,
) -> Result<u32, StoreError> {
    let sql = "SELECT COALESCE(MAX(version), 0) + 1 FROM filing
               WHERE share = ?1 AND basis = ?2 AND period_end = ?3";
    let key = params![filing.share.as_str(), filing.basis.code(), period_end];
    Ok(tx.query_row(sql, key, |row| row.get(0))?)
}

fn add_company(tx: &Transaction, filing: &FilingRecord) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO company (share, name, symbol, entity_kind) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (share) DO NOTHING",
        params![
            filing.share.as_str(),
            filing.company_name,
            filing.symbol,
            filing.entity_kind.code(),
        ],
    )?;
    Ok(())
}

fn insert_source(tx: &Transaction, source: &SourceRecord) -> Result<i64, StoreError> {
    tx.execute(
        "INSERT INTO source_file (kind, file_name, sha256, byte_len, fetched_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            source.kind.code(),
            source.file_name,
            source.sha256,
            i64::try_from(source.byte_len).unwrap_or(i64::MAX),
            instant(source.fetched_at),
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

fn insert(
    tx: &Transaction,
    filing: &FilingRecord,
    source_file_id: i64,
    period_end: &str,
    version: u32,
) -> Result<i64, StoreError> {
    tx.execute(
        "INSERT INTO filing (source_file_id, share, isin_origin, basis, standard, audited,
             period_start, period_end, filed_date, filed_time, filed_origin, version, accession,
             form)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            source_file_id,
            filing.share.as_str(),
            filing.isin_origin.code(),
            filing.basis.code(),
            filing.standard.code(),
            filing.audited,
            filing.period.start().map(|d| d.to_string()),
            period_end,
            filing.filed.date.to_string(),
            filing
                .filed
                .time
                .map(|t| t.strftime("%H:%M:%S").to_string()),
            filing.filed.origin.code(),
            version,
            filing.accession,
            filing.form,
        ],
    )?;
    let filing_id = tx.last_insert_rowid();

    let mut add_figure = tx.prepare_cached(
        "INSERT INTO figure (filing_id, metric, period_start, period_end, value, currency, tag)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for figure in &filing.figures {
        add_figure.execute(params![
            filing_id,
            figure.metric.code(),
            figure.period.start().map(|d| d.to_string()),
            figure.period.end().to_string(),
            figure.value.to_string(),
            figure.currency.as_str(),
            figure.tag,
        ])?;
    }
    let mut add_held = tx.prepare_cached(
        "INSERT INTO held_fact (filing_id, metric, tag, reason) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for held in &filing.held {
        add_held.execute(params![
            filing_id,
            held.metric.code(),
            held.tag,
            held.reason
        ])?;
    }
    Ok(filing_id)
}

/// The company's name, symbol and kind follow its most recent filing, whatever
/// order the files are imported in.
fn refresh_company(
    tx: &Transaction,
    filing: &FilingRecord,
    filing_id: i64,
) -> Result<(), StoreError> {
    let newest: i64 = tx.query_row(
        "SELECT id FROM filing WHERE share = ?1
         ORDER BY filed_date DESC, COALESCE(filed_time, '') DESC, id DESC LIMIT 1",
        [filing.share.as_str()],
        |row| row.get(0),
    )?;
    if newest == filing_id {
        tx.execute(
            "UPDATE company SET name = ?2, symbol = COALESCE(?3, symbol), entity_kind = ?4
             WHERE share = ?1",
            params![
                filing.share.as_str(),
                filing.company_name,
                filing.symbol,
                filing.entity_kind.code(),
            ],
        )?;
        // The filing may be older than a change of the symbol.
        tx.execute(
            "UPDATE company SET symbol = l.symbol FROM listing l
             WHERE l.share = company.share AND company.share = ?1",
            [filing.share.as_str()],
        )?;
    }
    Ok(())
}

/// Whole seconds in UTC, because a varying number of decimals would break text
/// ordering.
pub(crate) fn instant(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}
