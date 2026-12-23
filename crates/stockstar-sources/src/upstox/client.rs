use std::{num::NonZeroU32, time::Duration};

use jiff::{Timestamp, ToSpan, civil::Date};
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use stockstar_core::{Isin, Listing, PriceFetch, SourceKind, clean_text};

use super::{Token, UpstoxError, candles::Candles, shares};
use crate::{
    http::{Http, Pace, json_place},
    local_file::sha256_hex,
};

const API: &str = "https://api.upstox.com";
const LISTS: &str = "https://assets.upstox.com";

/// Upstox allows 50 requests a second, 500 a minute and 2000 in half an hour.
/// One a second stays inside all three, also when some are sent at once first.
const GAP: Duration = Duration::from_secs(1);
const AT_ONCE: NonZeroU32 = NonZeroU32::MIN.saturating_add(19);

/// There are several thousand shares on each exchange.
const FEWEST_SHARES: usize = 1000;

/// The longest range that one request for daily prices may cover.
const PAGE_YEARS: i32 = 10;

/// Many times larger than ten years of daily prices.
const MAX_RESPONSE_BYTES: usize = 5 * 1024 * 1024;

/// Many times larger than a packed list of shares.
const MAX_LIST_BYTES: usize = 64 * 1024 * 1024;

/// The share whose profile is asked for to try a token. Any other would do.
const WELL_KNOWN: &str = "INE002A01018";

/// What Upstox answers for an ISIN that it does not list.
const UNKNOWN_SHARE: &str = "UDAPI100011";

/// The connection to Upstox. It holds the rate limit, so use one for the whole
/// program.
pub struct Upstox {
    http: Http,
    base: Url,
    lists: Url,
    fewest_shares: usize,
    token: Option<Token>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exchange {
    Nse,
    Bse,
}

#[derive(Deserialize)]
struct Success<T> {
    data: T,
}

#[derive(Deserialize)]
struct Failure {
    errors: Vec<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(rename = "errorCode")]
    code: String,
    message: String,
}

impl Upstox {
    pub fn new() -> Result<Self, UpstoxError> {
        let pace = Pace {
            gap: GAP,
            at_once: AT_ONCE,
            timeout: Duration::from_secs(60),
            first_wait: Duration::from_secs(1),
        };
        let mut upstox = Self::connect(API, LISTS, &pace)?;
        upstox.fewest_shares = FEWEST_SHARES;
        Ok(upstox)
    }

    /// Talks to a stand-in for Upstox on this computer, for tests. Any other
    /// address must use HTTPS.
    pub fn for_tests(base: &str, gap: Duration) -> Result<Self, UpstoxError> {
        Self::connect(base, base, &Pace::for_tests(gap))
    }

    fn connect(base: &str, lists: &str, pace: &Pace) -> Result<Self, UpstoxError> {
        let parse = |raw| Url::parse(raw).map_err(|e| UpstoxError::Network(e.to_string()));
        let base = parse(base)?;
        Ok(Self {
            http: Http::new(&base, pace)?,
            base,
            lists: parse(lists)?,
            fewest_shares: 0,
            token: None,
        })
    }

    /// With a token, results can be asked for. Prices are always asked for
    /// without it.
    pub fn with_token(self, token: Option<Token>) -> Self {
        Self { token, ..self }
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    /// Tells whether Upstox accepts the token.
    pub async fn try_token(&self) -> Result<(), UpstoxError> {
        self.about(WELL_KNOWN, "profile").await.map(|_| ())
    }

    /// One answer about the results of a company, as it came.
    pub async fn about(&self, isin: &str, what: &str) -> Result<Vec<u8>, UpstoxError> {
        let token = self.token.as_ref().ok_or(UpstoxError::NoToken)?;
        let url = join(&self.base, &format!("/v2/fundamentals/{isin}/{what}"))?;
        self.get_as(Some(token), url, MAX_RESPONSE_BYTES).await
    }

    /// Every ordinary share on NSE and BSE.
    pub async fn shares(&self) -> Result<Vec<Listing>, UpstoxError> {
        let (nse, bse) = tokio::try_join!(self.list("NSE"), self.list("BSE"))?;
        shares::india(&nse, &bse, self.fewest_shares)
    }

    /// The shares of companies that are listed in the United States.
    pub async fn us_shares(&self) -> Result<Vec<Listing>, UpstoxError> {
        shares::united_states(&self.list("US").await?, self.fewest_shares)
    }

    async fn list(&self, exchange: &str) -> Result<Vec<u8>, UpstoxError> {
        let path = format!("/market-quote/instruments/exchange/{exchange}.json.gz");
        self.get(join(&self.lists, &path)?, MAX_LIST_BYTES).await
    }

    /// The days from the first to the last one on which the market was open,
    /// which are the days with a value of its main index.
    pub async fn market_days(&self, first: Date, last: Date) -> Result<Vec<Date>, UpstoxError> {
        let index = "NSE_INDEX%7CNifty%2050";
        let fetches = self
            .daily(index, SourceKind::UpstoxApi, first, last)
            .await?;
        let bars = fetches.iter().flat_map(|fetch| &fetch.bars);
        Ok(bars.map(|bar| bar.day).collect())
    }

    /// Daily prices from the first to the last day, both included, with one
    /// result for each request that was needed.
    pub async fn daily_prices(
        &self,
        exchange: Exchange,
        isin: &Isin,
        first: Date,
        last: Date,
    ) -> Result<Vec<PriceFetch>, UpstoxError> {
        // %7C is a "|".
        let (key, source) = match exchange {
            Exchange::Nse => (format!("NSE_EQ%7C{isin}"), SourceKind::UpstoxApi),
            Exchange::Bse => (format!("BSE_EQ%7C{isin}"), SourceKind::UpstoxBse),
        };
        self.daily(&key, source, first, last).await
    }

    async fn daily(
        &self,
        key: &str,
        source: SourceKind,
        first: Date,
        last: Date,
    ) -> Result<Vec<PriceFetch>, UpstoxError> {
        let mut fetches = Vec::new();
        let mut from = first;
        while from <= last {
            let next = from.saturating_add(PAGE_YEARS.years());
            let to = next.yesterday().unwrap_or(last).min(last);
            let page = self.page(key, from, to).await?;
            fetches.push(PriceFetch { source, ..page });
            if next <= from {
                break;
            }
            from = next;
        }
        Ok(fetches)
    }

    async fn page(&self, key: &str, first: Date, last: Date) -> Result<PriceFetch, UpstoxError> {
        // The last day comes before the first one.
        let path = format!("/v3/historical-candle/{key}/days/1/{last}/{first}");
        let body = self
            .get(join(&self.base, &path)?, MAX_RESPONSE_BYTES)
            .await?;
        // The error names a place and a type, but not the content.
        let candles: Success<Candles> =
            serde_json::from_slice(&body).map_err(|e| UpstoxError::BadResponse(json_place(&e)))?;
        let (bars, held) = candles.data.into_bars(first, last)?;
        Ok(PriceFetch {
            source: SourceKind::UpstoxApi,
            first_day: first,
            last_day: last,
            sha256: sha256_hex(&body),
            byte_len: body.len() as u64,
            fetched_at: Timestamp::now(),
            bars,
            held,
        })
    }

    async fn get(&self, url: Url, largest: usize) -> Result<Vec<u8>, UpstoxError> {
        self.get_as(None, url, largest).await
    }

    async fn get_as(
        &self,
        token: Option<&Token>,
        url: Url,
        largest: usize,
    ) -> Result<Vec<u8>, UpstoxError> {
        let (status, body) = self.http.get_as(token, url, largest).await?;
        if status.is_success() {
            return Ok(body);
        }
        if status == StatusCode::UNAUTHORIZED && token.is_some() {
            return Err(UpstoxError::BadToken);
        }
        let failure = serde_json::from_slice::<Failure>(&body).ok();
        match failure.and_then(|failure| failure.errors.into_iter().next()) {
            Some(problem) if problem.code == UNKNOWN_SHARE => Err(UpstoxError::UnknownShare),
            Some(problem) => Err(UpstoxError::Refused {
                code: clean_text(&problem.code),
                message: clean_text(&problem.message),
            }),
            None => Err(UpstoxError::BadResponse(format!("HTTP {status}"))),
        }
    }
}

fn join(base: &Url, path: &str) -> Result<Url, UpstoxError> {
    base.join(path)
        .map_err(|e| UpstoxError::Network(e.to_string()))
}
