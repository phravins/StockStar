//! What all adapters that use the network share: a limit on the number of
//! requests, a limit on the size of answers, and a second try when a source is
//! busy.

use std::{num::NonZeroU32, time::Duration};

use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use reqwest::{
    Client, Response, StatusCode, Url,
    header::{ACCEPT, AUTHORIZATION, HeaderValue},
    redirect::Policy,
};

/// How often to ask when a source is busy or out of reach.
pub(crate) const USUAL_TRIES: u32 = 4;

/// Names the program and nothing about its user.
const USER_AGENT: &str = concat!("stock-research-tool/", env!("CARGO_PKG_VERSION"));

pub(crate) struct Http {
    client: Client,
    limit: DefaultDirectRateLimiter,
    first_wait: Duration,
    tries: u32,
    limit_is_an_answer: bool,
}

/// How fast and how patiently to ask.
pub(crate) struct Pace {
    /// The time between two requests.
    pub gap: Duration,
    /// How many may go out without waiting, after a while without any.
    pub at_once: NonZeroU32,
    /// The longest time for one answer.
    pub timeout: Duration,
    /// The wait before the second try, which then doubles.
    pub first_wait: Duration,
    /// How often to ask, at least once. Every one may count for a daily limit.
    pub tries: u32,
    /// Whether "too many requests" is given back like any other answer. Services
    /// with a limit for each day use up more of it when they are asked again.
    pub limit_is_an_answer: bool,
}

impl Pace {
    /// For a stand-in on this computer.
    pub fn for_tests(gap: Duration) -> Self {
        Self {
            gap,
            at_once: NonZeroU32::MIN,
            timeout: Duration::from_secs(10),
            first_wait: Duration::from_millis(1),
            tries: USUAL_TRIES,
            limit_is_an_answer: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HttpError {
    /// The source is busy or broken (HTTP status).
    Unavailable(u16),
    Network(String),
    TooLarge,
}

impl Http {
    /// Only a stand-in on this computer may be asked without HTTPS.
    pub fn new(base: &Url, pace: &Pace) -> Result<Self, HttpError> {
        let is_this_computer = base.host_str() == Some("127.0.0.1");
        let client = Client::builder()
            .https_only(!is_this_computer)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(pace.timeout)
            .user_agent(USER_AGENT)
            .build()
            .map_err(network)?;
        let quota = Quota::with_period(pace.gap).unwrap_or(Quota::per_second(NonZeroU32::MIN));
        Ok(Self {
            client,
            limit: RateLimiter::direct(quota.allow_burst(pace.at_once)),
            first_wait: pace.first_wait,
            tries: pace.tries,
            limit_is_an_answer: pace.limit_is_an_answer,
        })
    }

    /// Gives the status and the body. Asks again, waiting longer each time,
    /// while the source is busy or out of reach.
    pub async fn get(&self, url: Url, largest: usize) -> Result<(StatusCode, Vec<u8>), HttpError> {
        self.get_as(None, url, largest).await
    }

    /// The same with the key of a user in a header, which is marked as secret. No
    /// error holds it, and none holds the address either.
    pub async fn get_as(
        &self,
        key: Option<&HeaderValue>,
        url: Url,
        largest: usize,
    ) -> Result<(StatusCode, Vec<u8>), HttpError> {
        let mut wait = self.first_wait;
        for _ in 1..self.tries {
            match self.get_once(key, url.clone(), largest).await {
                Err(HttpError::Unavailable(_) | HttpError::Network(_)) => {
                    tokio::time::sleep(wait).await;
                }
                done => return done,
            }
            wait *= 2;
        }
        self.get_once(key, url, largest).await
    }

    async fn get_once(
        &self,
        key: Option<&HeaderValue>,
        url: Url,
        largest: usize,
    ) -> Result<(StatusCode, Vec<u8>), HttpError> {
        self.limit.until_ready().await;
        let mut request = self.client.get(url).header(ACCEPT, "application/json");
        if let Some(key) = key {
            request = request.header(AUTHORIZATION, key.clone());
        }
        let response = request.send().await.map_err(network)?;
        let status = response.status();
        let body = read_body(response, largest).await?;
        let is_busy = status == StatusCode::TOO_MANY_REQUESTS && !self.limit_is_an_answer;
        if is_busy || status.is_server_error() {
            return Err(HttpError::Unavailable(status.as_u16()));
        }
        Ok((status, body))
    }
}

async fn read_body(mut response: Response, largest: usize) -> Result<Vec<u8>, HttpError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        if body.len() + chunk.len() > largest {
            return Err(HttpError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// The error with its causes, which say what really went wrong. The address is
/// left out, because it can be very long.
fn network(error: reqwest::Error) -> HttpError {
    let error = error.without_url();
    let mut text = error.to_string();
    let mut cause = std::error::Error::source(&error);
    while let Some(inner) = cause {
        text = format!("{text}: {inner}");
        cause = inner.source();
    }
    HttpError::Network(text)
}

/// A header with a secret in it, which no message shows.
pub(crate) fn secret(text: &str) -> Option<HeaderValue> {
    let mut header = HeaderValue::from_str(text).ok()?;
    header.set_sensitive(true);
    Some(header)
}

/// Says where JSON could not be read, but not what stands there.
pub(crate) fn json_place(error: &serde_json::Error) -> String {
    let (line, column, kind) = (error.line(), error.column(), error.classify());
    format!("line {line}, column {column}: {kind:?}")
}
