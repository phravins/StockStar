use rusqlite::{OptionalExtension, TransactionBehavior, params};
use stockstar_core::{Currency, DollarRate, EuroRate, RateFetch};

use crate::{Store, StoreError, read::parsed, write::instant};

impl Store {
    pub fn save_rates(&mut self, fetch: &RateFetch) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for rate in &fetch.rates {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO exchange_rate (day, currency, per_euro, sha256, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                rate.day.to_string(),
                rate.currency.as_str(),
                rate.per_euro.to_string(),
                fetch.sha256,
                instant(fetch.fetched_at),
            ])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// What a dollar cost in a currency on the last day that is stored.
    pub fn dollar_rate(&self, currency: Currency) -> Result<Option<DollarRate>, StoreError> {
        let mut statement = self.db.prepare_cached(
            "SELECT o.day, o.currency, o.per_euro, d.currency, d.per_euro
             FROM exchange_rate o JOIN exchange_rate d ON d.day = o.day AND d.currency = ?2
             WHERE o.currency = ?1 ORDER BY o.day DESC LIMIT 1",
        )?;
        let both = statement
            .query_row([currency.as_str(), Currency::USD.as_str()], |row| {
                let rate = |currency: usize, per_euro: usize| -> rusqlite::Result<EuroRate> {
                    Ok(EuroRate {
                        currency: parsed(row, currency)?,
                        per_euro: parsed(row, per_euro)?,
                        day: parsed(row, 0)?,
                    })
                };
                Ok((rate(1, 2)?, rate(3, 4)?))
            })
            .optional()?;
        Ok(both.and_then(|(other, dollar)| DollarRate::from_euro(&other, &dollar)))
    }
}
