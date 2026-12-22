use std::{num::NonZeroU32, time::Duration};

use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use jiff::{Timestamp, ToSpan, civil::Date};
use reqwest::{Client, Response, StatusCode, Url, header::ACCEPT, redirect::Policy};
use serde::Deserialize;
use stockstar_core::{Isin, PriceFetch, SourceKind, clean_text};

use super::{UpstoxError, candles::Candles};
use crate::local_file::sha256_hex;

const API: &str = "https://api.upstox.com";

/// Upstox allows 50 requests a second, 500 a minute and 2000 in half an hour.
/// One a second stays inside all three.
const GAP: Duration = Duration::from_secs(1);

/// The longest range that one request for daily prices may cover.
const PAGE_YEARS: i32 = 10;

/// Many times larger than ten years of daily prices.
const MAX_RESPONSE_BYTES: usize = 5 * 1024 * 1024;

const ATTEMPTS: u32 = 4;

/// What Upstox answers for an ISIN that it does not list.
const UNKNOWN_SHARE: &str = "UDAPI100011";

/// The connection to Upstox. It holds the rate limit, so use one for the whole
/// program.
pub struct Upstox {
    http: Client,
    base: Url,
    limit: DefaultDirectRateLimiter,
    first_wait: Duration,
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
        Self::connect(API, GAP, Duration::from_secs(1))
    }

    /// Talks to a stand-in for Upstox on this computer, for tests. Any other
    /// address must use HTTPS.
    pub fn for_tests(base: &str, gap: Duration) -> Result<Self, UpstoxError> {
        Self::connect(base, gap, Duration::from_millis(1))
    }

    fn connect(base: &str, gap: Duration, first_wait: Duration) -> Result<Self, UpstoxError> {
        let base = Url::parse(base).map_err(|e| UpstoxError::Network(e.to_string()))?;
        let is_this_computer = base.host_str() == Some("127.0.0.1");
        let http = Client::builder()
            .https_only(!is_this_computer)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .user_agent(concat!("stockstar/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(UpstoxError::network)?;
        // One at a time and evenly spaced, so that there are never bursts.
        let quota = Quota::with_period(gap).unwrap_or(Quota::per_second(NonZeroU32::MIN));
        let limit = RateLimiter::direct(quota.allow_burst(NonZeroU32::MIN));
        Ok(Self {
            http,
            base,
            limit,
            first_wait,
        })
    }

    /// Daily prices on NSE from the first to the last day, both included, with
    /// one result for each request that was needed.
    pub async fn daily_prices(
        &self,
        isin: &Isin,
        first: Date,
        last: Date,
    ) -> Result<Vec<PriceFetch>, UpstoxError> {
        let mut fetches = Vec::new();
        let mut from = first;
        while from <= last {
            let next = from.saturating_add(PAGE_YEARS.years());
            let to = next.yesterday().unwrap_or(last).min(last);
            fetches.push(self.page(isin, from, to).await?);
            if next <= from {
                break;
            }
            from = next;
        }
        Ok(fetches)
    }

    async fn page(&self, isin: &Isin, first: Date, last: Date) -> Result<PriceFetch, UpstoxError> {
        // The last day comes before the first one, and %7C is a "|".
        let path = format!("/v3/historical-candle/NSE_EQ%7C{isin}/days/1/{last}/{first}");
        let url = self
            .base
            .join(&path)
            .map_err(|e| UpstoxError::Network(e.to_string()))?;
        let body = self.get(url).await?;
        // The error names a place and a type, but not the content.
        let candles: Success<Candles> = serde_json::from_slice(&body).map_err(|e| {
            let (line, column, kind) = (e.line(), e.column(), e.classify());
            UpstoxError::BadResponse(format!("line {line}, column {column}: {kind:?}"))
        })?;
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

    /// Asks again, waiting longer each time, while Upstox is busy or out of
    /// reach.
    async fn get(&self, url: Url) -> Result<Vec<u8>, UpstoxError> {
        let mut wait = self.first_wait;
        for _ in 1..ATTEMPTS {
            match self.get_once(url.clone()).await {
                Err(error) if error.is_passing() => tokio::time::sleep(wait).await,
                done => return done,
            }
            wait *= 2;
        }
        self.get_once(url).await
    }

    async fn get_once(&self, url: Url) -> Result<Vec<u8>, UpstoxError> {
        self.limit.until_ready().await;
        let request = self.http.get(url).header(ACCEPT, "application/json");
        let response = request.send().await.map_err(UpstoxError::network)?;
        let status = response.status();
        let body = read_body(response).await?;
        if status.is_success() {
            return Ok(body);
        }
        if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err(UpstoxError::Unavailable(status.as_u16()));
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

async fn read_body(mut response: Response) -> Result<Vec<u8>, UpstoxError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(UpstoxError::network)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(UpstoxError::BadResponse("it is too large".to_owned()));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
