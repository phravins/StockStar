use std::{num::NonZeroU32, time::Duration};

use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use jiff::{Timestamp, ToSpan, civil::Date};
use reqwest::{
    Client, Method, RequestBuilder, Response, StatusCode, Url,
    header::{AUTHORIZATION, HeaderValue},
    redirect::Policy,
};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use stockstar_core::{Instrument, PriceFetch, SourceKind, clean_text};

use super::{
    KiteError, Session,
    candles::Candles,
    instruments::read_shares,
    session::{checksum, end_of_session},
};
use crate::local_file::sha256_hex;

const API: &str = "https://api.kite.trade";

/// How many days one price request may cover. Kite's documents give no limit;
/// its forum mentions 2000 days, so this stays well inside it.
pub const PAGE_DAYS: i32 = 1000;

/// Kite allows 3 price requests a second and 10 others.
const PRICE_GAP: Duration = Duration::from_millis(340);
const OTHER_GAP: Duration = Duration::from_millis(110);

/// Larger than the full list of instruments.
const MAX_RESPONSE_BYTES: usize = 20 * 1024 * 1024;

const ATTEMPTS: u32 = 4;

/// The connection to Kite. Clones of a request share its rate limits, so use
/// one for the whole program.
pub struct Kite {
    http: Client,
    base: Url,
    prices: DefaultDirectRateLimiter,
    others: DefaultDirectRateLimiter,
    first_wait: Duration,
}

#[derive(Deserialize)]
struct Success<T> {
    data: T,
}

#[derive(Deserialize)]
struct Failure {
    #[serde(default)]
    message: String,
    #[serde(default)]
    error_type: String,
}

#[derive(Deserialize)]
struct Login {
    access_token: SecretString,
}

impl Kite {
    pub fn new() -> Result<Self, KiteError> {
        Self::connect(API, Duration::from_secs(1))
    }

    /// Talks to a stand-in for Kite on this computer, for tests. Any other
    /// address must use HTTPS.
    pub fn for_tests(base: &str) -> Result<Self, KiteError> {
        Self::connect(base, Duration::from_millis(1))
    }

    fn connect(base: &str, first_wait: Duration) -> Result<Self, KiteError> {
        let base = Url::parse(base).map_err(|e| KiteError::Network(e.to_string()))?;
        let is_this_computer = base.host_str() == Some("127.0.0.1");
        let http = Client::builder()
            .https_only(!is_this_computer)
            // A redirect could carry the access token somewhere else.
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .user_agent(concat!("stockstar/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(KiteError::network)?;
        Ok(Self {
            http,
            base,
            prices: one_every(PRICE_GAP),
            others: one_every(OTHER_GAP),
            first_wait,
        })
    }

    /// Exchanges the one-time request token for a session.
    pub async fn log_in(
        &self,
        api_key: &str,
        api_secret: &SecretString,
        request_token: &SecretString,
        now: Timestamp,
    ) -> Result<Session, KiteError> {
        let form = [
            ("api_key", api_key),
            ("request_token", request_token.expose_secret()),
            ("checksum", &checksum(api_key, request_token, api_secret)),
        ];
        let request = self.request(Method::POST, "/session/token")?.form(&form);
        // Sent once only, because the request token works once.
        self.others.until_ready().await;
        let body = send(request).await.map_err(|error| match error {
            KiteError::SessionEnded => KiteError::Refused {
                kind: "TokenException".to_owned(),
                message: "the API secret is wrong, or the login page was used too long ago"
                    .to_owned(),
            },
            other => other,
        })?;
        let login: Success<Login> = parse(&body)?;
        Ok(Session {
            api_key: api_key.to_owned(),
            access_token: login.data.access_token,
            ends_at: end_of_session(now),
        })
    }

    /// Makes the access token useless before it would end by itself.
    pub async fn log_out(&self, session: &Session) -> Result<(), KiteError> {
        let token = session.access_token.expose_secret();
        let query = [
            ("api_key", session.api_key.as_str()),
            ("access_token", token),
        ];
        let request = self
            .request(Method::DELETE, "/session/token")?
            .query(&query);
        self.others.until_ready().await;
        send(request).await.map(drop)
    }

    /// The shares listed on NSE.
    pub async fn shares(&self, session: &Session) -> Result<Vec<Instrument>, KiteError> {
        let request = self.get("/instruments/NSE", session)?;
        read_shares(&self.repeat(&self.others, request).await?)
    }

    /// Daily prices from the first to the last day, both included, with one
    /// result for each request that was needed.
    pub async fn daily_prices(
        &self,
        session: &Session,
        token: u32,
        first: Date,
        last: Date,
    ) -> Result<Vec<PriceFetch>, KiteError> {
        let mut fetches = Vec::new();
        let mut from = first;
        while from <= last {
            let to = from.saturating_add((PAGE_DAYS - 1).days()).min(last);
            fetches.push(self.price_page(session, token, from, to).await?);
            match to.tomorrow() {
                Ok(next) => from = next,
                Err(_) => break,
            }
        }
        Ok(fetches)
    }

    async fn price_page(
        &self,
        session: &Session,
        token: u32,
        first: Date,
        last: Date,
    ) -> Result<PriceFetch, KiteError> {
        let path = format!("/instruments/historical/{token}/day");
        let range = [
            ("from", format!("{first} 00:00:00")),
            ("to", format!("{last} 23:59:59")),
        ];
        let request = self.get(&path, session)?.query(&range);
        let body = self.repeat(&self.prices, request).await?;
        let candles: Success<Candles> = parse(&body)?;
        let (bars, held) = candles.data.into_bars(first, last)?;
        Ok(PriceFetch {
            source: SourceKind::KiteApi,
            first_day: first,
            last_day: last,
            sha256: sha256_hex(&body),
            byte_len: body.len() as u64,
            fetched_at: Timestamp::now(),
            bars,
            held,
        })
    }

    fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, KiteError> {
        let url = self
            .base
            .join(path)
            .map_err(|e| KiteError::Network(e.to_string()))?;
        Ok(self.http.request(method, url).header("X-Kite-Version", "3"))
    }

    fn get(&self, path: &str, session: &Session) -> Result<RequestBuilder, KiteError> {
        let token = session.access_token.expose_secret();
        let mut value = HeaderValue::from_str(&format!("token {}:{token}", session.api_key))
            .map_err(|_| KiteError::SessionEnded)?;
        value.set_sensitive(true);
        Ok(self
            .request(Method::GET, path)?
            .header(AUTHORIZATION, value))
    }

    /// Sends a request that is safe to send again, waiting longer each time
    /// that Kite is busy or out of reach.
    async fn repeat(
        &self,
        limit: &DefaultDirectRateLimiter,
        request: RequestBuilder,
    ) -> Result<Vec<u8>, KiteError> {
        let mut wait = self.first_wait;
        for _ in 1..ATTEMPTS {
            let Some(copy) = request.try_clone() else {
                break;
            };
            limit.until_ready().await;
            match send(copy).await {
                Err(error) if error.is_passing() => tokio::time::sleep(wait).await,
                done => return done,
            }
            wait *= 2;
        }
        limit.until_ready().await;
        send(request).await
    }
}

/// Lets one request through at a time, evenly spaced, so that no second ever
/// holds more than the allowed number.
fn one_every(gap: Duration) -> DefaultDirectRateLimiter {
    let quota = Quota::with_period(gap).unwrap_or(Quota::per_second(NonZeroU32::MIN));
    RateLimiter::direct(quota.allow_burst(NonZeroU32::MIN))
}

async fn send(request: RequestBuilder) -> Result<Vec<u8>, KiteError> {
    let response = request.send().await.map_err(KiteError::network)?;
    let status = response.status();
    let body = read_body(response).await?;
    if status.is_success() {
        return Ok(body);
    }
    if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
        return Err(KiteError::Unavailable(status.as_u16()));
    }
    match serde_json::from_slice::<Failure>(&body) {
        Ok(failure) if failure.error_type == "TokenException" => Err(KiteError::SessionEnded),
        Ok(failure) => Err(KiteError::Refused {
            kind: clean_text(&failure.error_type),
            message: clean_text(&failure.message),
        }),
        Err(_) => Err(KiteError::BadResponse(format!("HTTP {status}"))),
    }
}

async fn read_body(mut response: Response) -> Result<Vec<u8>, KiteError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(KiteError::network)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(KiteError::BadResponse("it is too large".to_owned()));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn parse<'a, T: Deserialize<'a>>(body: &'a [u8]) -> Result<T, KiteError> {
    // The error names a place and a type, not the content, which could be
    // secret.
    serde_json::from_slice(body).map_err(|e| {
        KiteError::BadResponse(format!(
            "line {}, column {}: {:?}",
            e.line(),
            e.column(),
            e.classify()
        ))
    })
}
