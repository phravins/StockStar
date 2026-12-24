use rusqlite::Connection;

use crate::StoreError;

/// Applied in order. Never edit one that has been released; add another.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_filings.sql"),
    include_str!("../migrations/0002_prices.sql"),
    include_str!("../migrations/0003_prices_by_isin.sql"),
    include_str!("../migrations/0004_rescaled_prices.sql"),
    include_str!("../migrations/0005_all_shares.sql"),
    include_str!("../migrations/0006_bse_and_us.sql"),
    include_str!("../migrations/0007_watchlist.sql"),
    include_str!("../migrations/0008_us_ratings.sql"),
    include_str!("../migrations/0009_collected_results.sql"),
];

pub(crate) fn run(db: &mut Connection) -> Result<(), StoreError> {
    // An immediate transaction stops two programs from upgrading at once.
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let done: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let known = MIGRATIONS.len() as u32;
    if done > known {
        return Err(StoreError::TooNew { found: done, known });
    }
    for sql in &MIGRATIONS[done as usize..] {
        tx.execute_batch(sql)?;
    }
    tx.pragma_update(None, "user_version", known)?;
    tx.commit()?;
    Ok(())
}
