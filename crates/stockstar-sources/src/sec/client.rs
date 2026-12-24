use std::{num::NonZeroU32, time::Duration};

use jiff::{Timestamp, civil::Date};
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use stockstar_core::{FilingRecord, Listing, NewerFiling, clean_text, parse_date};
use thiserror::Error;

use super::{
    facts::{self, Owner},
    tags::kind,
};
use crate::http::{Http, HttpError, Pace, USUAL_TRIES, json_place};

const DATA: &str = "https://data.sec.gov";

/// The SEC allows ten requests a second.
const GAP: Duration = Duration::from_millis(200);

/// The files of the largest banks have some twenty million bytes.
const MAX_RESPONSE_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SecError {
    #[error("the number of this company at the SEC is not known, so its results cannot be found")]
    UnknownCompany,
    #[error(
        "at the SEC the symbol {symbol} no longer belongs to {name}, so its results are not used"
    )]
    OtherSymbol { symbol: String, name: String },
    #[error("the SEC has no results of this company as data")]
    NoResults,
    #[error("the SEC refused the request (HTTP {0})")]
    Refused(u16),
    #[error("the SEC is not available now (HTTP {0}); try again later")]
    Unavailable(u16),
    #[error("cannot reach the SEC: {0}")]
    Network(String),
    #[error("the SEC sent a response that does not make sense: {0}")]
    BadResponse(String),
}

impl From<HttpError> for SecError {
    fn from(error: HttpError) -> Self {
        match error {
            HttpError::Unavailable(status) => Self::Unavailable(status),
            HttpError::Network(reason) => Self::Network(reason),
            HttpError::TooLarge => Self::BadResponse("it is too large".to_owned()),
        }
    }
}

/// The connection to the SEC. It holds the rate limit, so use one for the whole
/// program.
pub struct Sec {
    http: Http,
    base: Url,
}

/// What the SEC knows about a company.
#[derive(Deserialize)]
struct Registrant {
    name: String,
    #[serde(default)]
    sic: String,
    #[serde(default)]
    tickers: Vec<String>,
    #[serde(default)]
    filings: Lists,
}

#[derive(Default, Deserialize)]
struct Lists {
    #[serde(default)]
    recent: Recent,
}

/// The latest filings of every kind, with one entry in each list for each.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Recent {
    form: Vec<String>,
    filing_date: Vec<String>,
    report_date: Vec<String>,
}

/// The forms that hold results of a quarter or a year.
const FORMS: [&str; 4] = ["10-K", "10-Q", "20-F", "40-F"];

impl Recent {
    /// The last results, if they are for a later day than `known`.
    fn after(&self, known: Date) -> Option<NewerFiling> {
        let filings = self.form.iter().zip(&self.report_date);
        let filings = filings.zip(&self.filing_date);
        let results = filings.filter_map(|((form, period_end), filed)| {
            let form = FORMS.contains(&form.as_str()).then(|| form.clone())?;
            Some(NewerFiling {
                form,
                period_end: parse_date(period_end)?,
                filed: parse_date(filed)?,
            })
        });
        results
            .filter(|filing| filing.period_end > known)
            .max_by_key(|filing| filing.period_end)
    }
}

/// The results of one company.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filed {
    /// Oldest first, and never empty.
    pub filings: Vec<FilingRecord>,
    /// Results that the data lacks, as for many companies from other countries
    /// whose reports of 2026 use the newest version of the IFRS tags.
    pub newer: Option<NewerFiling>,
}

impl Sec {
    pub fn new() -> Result<Self, SecError> {
        let pace = Pace {
            gap: GAP,
            at_once: NonZeroU32::MIN,
            timeout: Duration::from_secs(120),
            first_wait: Duration::from_secs(1),
            tries: USUAL_TRIES,
            limit_is_an_answer: false,
        };
        Self::connect(DATA, &pace)
    }

    /// Talks to a stand-in for the SEC on this computer, for tests.
    pub fn for_tests(base: &str) -> Result<Self, SecError> {
        Self::connect(base, &Pace::for_tests(Duration::from_millis(1)))
    }

    fn connect(base: &str, pace: &Pace) -> Result<Self, SecError> {
        let base = Url::parse(base).map_err(|e| SecError::Network(e.to_string()))?;
        let http = Http::new(&base, pace)?;
        Ok(Self { http, base })
    }

    /// All results of the company behind a share.
    pub async fn filings(&self, share: &Listing) -> Result<Filed, SecError> {
        let cik = share.cik.ok_or(SecError::UnknownCompany)?;
        let about = self.get(&format!("/submissions/CIK{cik:010}.json")).await?;
        let about: Registrant = serde_json::from_slice(&about.ok_or(SecError::UnknownCompany)?)
            .map_err(|e| SecError::BadResponse(json_place(&e)))?;
        // The SEC writes BRK-B for BRK.B.
        let has_symbol = |ticker: &String| ticker.replace('-', ".") == share.symbol;
        if !about.tickers.iter().any(has_symbol) {
            return Err(SecError::OtherSymbol {
                symbol: share.symbol.clone(),
                name: clean_text(&about.name),
            });
        }
        let path = format!("/api/xbrl/companyfacts/CIK{cik:010}.json");
        let facts = self.get(&path).await?.ok_or(SecError::NoResults)?;
        let owner = Owner {
            share: &share.id,
            symbol: &share.symbol,
            name: &share.name,
            kind: kind(&about.sic),
        };
        let file_name = format!("CIK{cik:010}.json");
        let filings = facts::read(&file_name, &facts, &owner, Timestamp::now())
            .map_err(SecError::BadResponse)?;
        let latest = filings.iter().map(|filing| filing.period.end()).max();
        let newer = about
            .filings
            .recent
            .after(latest.ok_or(SecError::NoResults)?);
        Ok(Filed { filings, newer })
    }

    /// Gives nothing when the SEC does not have the file.
    async fn get(&self, path: &str) -> Result<Option<Vec<u8>>, SecError> {
        let url = self.base.join(path);
        let url = url.map_err(|e| SecError::Network(e.to_string()))?;
        let (status, body) = self.http.get(url, MAX_RESPONSE_BYTES).await?;
        match status {
            StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => Ok(Some(body)),
            status => Err(SecError::Refused(status.as_u16())),
        }
    }
}
