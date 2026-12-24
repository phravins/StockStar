use std::{num::NonZeroU32, time::Duration};

use jiff::Timestamp;
use reqwest::Url;
use serde::Deserialize;
use stockstar_core::{Basis, CollectedResults, Listing, SourceKind, SourceRecord, clean_text};
use thiserror::Error;

use super::results::{Data, read};
use crate::{
    http::{Http, HttpError, Pace, json_place},
    key::Key,
    local_file::sha256_hex,
};

const API: &str = "https://api.fincrux.org";

/// Many times larger than the results of one company.
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// The free requests come back after this time, if the service does not say
/// when.
const A_DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FincruxError {
    #[error(
        "Fincrux does not accept the key; press k in the dashboard and paste it once more, or get a \
         new one at fincrux.org"
    )]
    BadKey,
    #[error("the free requests of today at Fincrux are used up; it goes on tomorrow")]
    UsedUp {
        /// When it takes requests again.
        wait: Duration,
    },
    #[error("Fincrux has no such results of this company")]
    NoResults,
    #[error("Fincrux gives the results of another share: {0}")]
    OtherShare(String),
    #[error("Fincrux refused the request: {0}")]
    Refused(String),
    #[error("Fincrux is not available now (HTTP {0}); try again later")]
    Unavailable(u16),
    #[error("cannot reach Fincrux: {0}")]
    Network(String),
    #[error("Fincrux sent a response that does not make sense: {0}")]
    BadResponse(String),
}

impl From<HttpError> for FincruxError {
    fn from(error: HttpError) -> Self {
        match error {
            HttpError::Unavailable(status) => Self::Unavailable(status),
            HttpError::Network(reason) => Self::Network(reason),
            HttpError::TooLarge => Self::BadResponse("it is too large".to_owned()),
        }
    }
}

/// The connection to Fincrux.
pub struct Fincrux {
    http: Http,
    base: Url,
    key: Key,
}

#[derive(Deserialize)]
struct Answer {
    trading_symbol: String,
    company: String,
    data: Data,
}

#[derive(Deserialize)]
struct Failure {
    #[serde(alias = "message", alias = "error")]
    detail: String,
}

impl Fincrux {
    pub fn new(key: Key) -> Result<Self, FincruxError> {
        let pace = Pace {
            gap: Duration::from_secs(1),
            at_once: NonZeroU32::MIN,
            timeout: Duration::from_secs(60),
            first_wait: Duration::from_secs(1),
            // There are five requests a day, so none is spent on a second try.
            tries: 1,
            limit_is_an_answer: true,
        };
        Self::connect(API, &pace, key)
    }

    /// Talks to a stand-in for the service on this computer, for tests.
    pub fn for_tests(base: &str, key: Key) -> Result<Self, FincruxError> {
        let pace = Pace {
            tries: 1,
            limit_is_an_answer: true,
            ..Pace::for_tests(Duration::from_millis(1))
        };
        Self::connect(base, &pace, key)
    }

    fn connect(base: &str, pace: &Pace, key: Key) -> Result<Self, FincruxError> {
        let base = Url::parse(base).map_err(|e| FincruxError::Network(e.to_string()))?;
        Ok(Self {
            http: Http::new(&base, pace)?,
            base,
            key,
        })
    }

    /// The results of the last years and quarters of a company on NSE. This is
    /// one request.
    pub async fn results(
        &self,
        share: &Listing,
        basis: Basis,
    ) -> Result<CollectedResults, FincruxError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| FincruxError::Network("the address is wrong".to_owned()))?
            .extend(["api", "financials", &share.symbol]);
        // The service takes the key only here. No message shows the address.
        url.query_pairs_mut()
            .append_pair("api_key", self.key.text())
            .append_pair("statement_type", basis.code());
        let (status, body) = self.http.get(url, MAX_RESPONSE_BYTES).await?;
        if !status.is_success() {
            return Err(self.refusal(status.as_u16(), &body));
        }
        let answer: Answer =
            serde_json::from_slice(&body).map_err(|e| FincruxError::BadResponse(json_place(&e)))?;
        if !answer
            .trading_symbol
            .trim()
            .eq_ignore_ascii_case(&share.symbol)
        {
            let found = format!("{} ({})", answer.company, answer.trading_symbol);
            return Err(FincruxError::OtherShare(clean_text(&found)));
        }
        let source = SourceRecord {
            kind: SourceKind::Fincrux,
            file_name: format!("{} {}", share.symbol, basis.label().to_lowercase()),
            sha256: sha256_hex(&body),
            byte_len: body.len() as u64,
            fetched_at: Timestamp::now(),
        };
        let results =
            read(&answer.data, share, basis, source).map_err(FincruxError::BadResponse)?;
        // The tables can be there without a single number.
        if results.figures.is_empty() && results.held.is_empty() {
            return Err(FincruxError::NoResults);
        }
        Ok(results)
    }

    fn refusal(&self, status: u16, body: &[u8]) -> FincruxError {
        let why = serde_json::from_slice::<Failure>(body).map_or(String::new(), |f| f.detail);
        let why = self.key.hide_in(&clean_text(&why));
        match status {
            401 => FincruxError::BadKey,
            403 if why.to_lowercase().contains("key") => FincruxError::BadKey,
            404 => FincruxError::NoResults,
            429 => FincruxError::UsedUp {
                wait: seconds_in(&why).unwrap_or(A_DAY),
            },
            _ if why.is_empty() => FincruxError::Refused(format!("HTTP {status}")),
            _ => FincruxError::Refused(why),
        }
    }
}

/// The time in "Expected available in 3600 seconds".
fn seconds_in(text: &str) -> Option<Duration> {
    let (before, _) = text.split_once(" second")?;
    let seconds: u64 = before.rsplit(' ').next()?.parse().ok()?;
    Some(Duration::from_secs(seconds).min(A_DAY))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_to_wait_is_read() {
        let seconds = |text| seconds_in(text).map(|time| time.as_secs());
        let text = "Request was throttled. Expected available in 3600 seconds.";
        assert_eq!(seconds(text), Some(3600));
        assert_eq!(seconds("Expected available in 1 second."), Some(1));
        assert_eq!(seconds("in 99999999 seconds"), Some(A_DAY.as_secs()));
        assert_eq!(seconds("in some seconds"), None);
        assert_eq!(seconds("later"), None);
    }
}
