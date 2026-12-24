use std::{
    collections::{BTreeMap, VecDeque},
    num::NonZeroU32,
    sync::{Arc, LazyLock},
    time::Duration,
};

use jiff::{Timestamp, ToSpan, civil::Date};
use reqwest::{Url, header::HeaderValue};
use rust_decimal::Decimal;
use serde::Deserialize;
use stockstar_core::{
    DailyBar, HeldBar, Listing, PriceFetch, SourceKind, Venue, clean_text, parse_date,
};
use thiserror::Error;
use tokio::{sync::Mutex, time::Instant};

use crate::{
    http::{Http, HttpError, Pace, USUAL_TRIES, json_place, secret},
    key::Key,
    local_file::sha256_hex,
};

const API: &str = "https://api.twelvedata.com";

/// What the free key allows.
const A_MINUTE: usize = 8;
/// The service counts whole minutes of its own clock, so a little more.
const MINUTE: Duration = Duration::from_secs(61);

/// One answer has 5,000 days at most, which are more than 19 years.
const MOST_DAYS: u32 = 5000;
const PAGE_YEARS: i32 = 15;

/// Many times larger than an answer with that many days.
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TwelveDataError {
    #[error(
        "Twelve Data does not accept the key; press k in the dashboard and paste it once more, or \
         get a new one at twelvedata.com"
    )]
    BadKey,
    #[error("the free requests of today at Twelve Data are used up; it goes on tomorrow")]
    UsedUp,
    #[error("Twelve Data takes no more requests in this minute; try again in a minute")]
    Busy,
    #[error("Twelve Data does not have this share")]
    UnknownShare,
    #[error("Twelve Data gives the prices of another share: {0}")]
    OtherShare(String),
    #[error("Twelve Data refused the request: {0}")]
    Refused(String),
    #[error("Twelve Data is not available now (HTTP {0}); try again later")]
    Unavailable(u16),
    #[error("cannot reach Twelve Data: {0}")]
    Network(String),
    #[error("Twelve Data sent a response that does not make sense: {0}")]
    BadResponse(String),
}

impl TwelveDataError {
    /// Whether another source is to be asked for this share, because this one
    /// will not have it tomorrow either.
    pub fn is_about_the_share(&self) -> bool {
        matches!(
            self,
            Self::UnknownShare | Self::OtherShare(_) | Self::Refused(_)
        )
    }
}

impl From<HttpError> for TwelveDataError {
    fn from(error: HttpError) -> Self {
        match error {
            HttpError::Unavailable(status) => Self::Unavailable(status),
            HttpError::Network(reason) => Self::Network(reason),
            HttpError::TooLarge => bad("it is too large"),
        }
    }
}

fn bad(reason: impl Into<String>) -> TwelveDataError {
    TwelveDataError::BadResponse(reason.into())
}

/// When the last requests of this program were sent, whichever part of it sent
/// them.
static SENT: LazyLock<Arc<Mutex<VecDeque<Instant>>>> = LazyLock::new(Arc::default);

/// The connection to Twelve Data. All of them count their requests together.
#[derive(Clone)]
pub struct TwelveData {
    http: Arc<Http>,
    base: Url,
    key: Key,
    header: HeaderValue,
    sent: Arc<Mutex<VecDeque<Instant>>>,
    minute: Duration,
}

/// Errors come with a code of their own, sometimes with the status 200.
#[derive(Deserialize)]
struct Failure {
    code: u16,
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct Series {
    meta: Meta,
    values: Vec<Value>,
}

#[derive(Deserialize)]
struct Meta {
    symbol: String,
    interval: String,
    currency: String,
    exchange: String,
    exchange_timezone: String,
}

/// Numbers come as text, so they never pass through a floating point number.
#[derive(Deserialize)]
struct Value {
    datetime: String,
    open: String,
    high: String,
    low: String,
    close: String,
    volume: Option<String>,
}

impl TwelveData {
    pub fn new(key: Key) -> Result<Self, TwelveDataError> {
        let pace = Pace {
            gap: Duration::from_millis(100),
            at_once: NonZeroU32::MIN,
            timeout: Duration::from_secs(60),
            first_wait: Duration::from_secs(1),
            tries: USUAL_TRIES,
            limit_is_an_answer: true,
        };
        let client = Self::connect(API, &pace, key, MINUTE)?;
        Ok(Self {
            sent: Arc::clone(&SENT),
            ..client
        })
    }

    /// Talks to a stand-in for the service on this computer, for tests. Its
    /// minutes can be shorter.
    pub fn for_tests(base: &str, key: Key, minute: Duration) -> Result<Self, TwelveDataError> {
        let pace = Pace {
            tries: 1,
            limit_is_an_answer: true,
            ..Pace::for_tests(Duration::from_millis(1))
        };
        Self::connect(base, &pace, key, minute)
    }

    fn connect(
        base: &str,
        pace: &Pace,
        key: Key,
        minute: Duration,
    ) -> Result<Self, TwelveDataError> {
        let base = Url::parse(base).map_err(|e| TwelveDataError::Network(e.to_string()))?;
        let header = secret(&format!("apikey {}", key.text())).ok_or(TwelveDataError::BadKey)?;
        Ok(Self {
            http: Arc::new(Http::new(&base, pace)?),
            base,
            key,
            header,
            sent: Arc::default(),
            minute,
        })
    }

    /// Tells whether the service accepts the key.
    pub async fn try_key(&self) -> Result<(), TwelveDataError> {
        let body = self.get("/api_usage", &[]).await?;
        let answer: serde_json::Value =
            serde_json::from_slice(&body).map_err(|e| bad(json_place(&e)))?;
        match answer.get("plan_limit") {
            Some(_) => Ok(()),
            None => Err(bad("it does not say what the key allows")),
        }
    }

    /// Daily prices from the first to the last day, both included, on the scale
    /// of today, with one result for each request that was needed.
    pub async fn daily_prices(
        &self,
        share: &Listing,
        first: Date,
        last: Date,
    ) -> Result<Vec<PriceFetch>, TwelveDataError> {
        let mut fetches = Vec::new();
        let mut from = first;
        while from <= last {
            let next = from.saturating_add(PAGE_YEARS.years());
            let to = next.yesterday().unwrap_or(last).min(last);
            fetches.push(self.page(share, from, to, "splits").await?);
            if next <= from {
                break;
            }
            from = next;
        }
        Ok(fetches)
    }

    /// The day of the last split within these days, of which `bars` are the
    /// prices on the scale of today. The prices as they were paid tell it.
    pub async fn last_split(
        &self,
        share: &Listing,
        bars: &[DailyBar],
    ) -> Result<Option<Date>, TwelveDataError> {
        let [first, .., last] = bars else {
            return Ok(None);
        };
        let first = first.day.max(last.day.saturating_sub(PAGE_YEARS.years()));
        let paid = self.page(share, first, last.day, "none").await?;
        let paid: BTreeMap<Date, Decimal> =
            paid.bars.iter().map(|bar| (bar.day, bar.close)).collect();
        let is_scaled = |bar: &DailyBar| {
            let paid = paid.get(&bar.day).copied().unwrap_or(bar.close);
            (bar.close - paid).abs() > paid / Decimal::ONE_HUNDRED
        };
        let before = bars.iter().rposition(is_scaled);
        Ok(before.and_then(|place| Some(bars.get(place + 1)?.day)))
    }

    async fn page(
        &self,
        share: &Listing,
        first: Date,
        last: Date,
        adjust: &str,
    ) -> Result<PriceFetch, TwelveDataError> {
        let symbol = share.id.us_symbol().ok_or(TwelveDataError::UnknownShare)?;
        // The service leaves out the day that ends the range.
        let end = last.tomorrow().unwrap_or(last);
        let question = [
            ("symbol", symbol.to_owned()),
            ("interval", "1day".to_owned()),
            ("country", "United States".to_owned()),
            ("start_date", first.to_string()),
            ("end_date", end.to_string()),
            ("outputsize", MOST_DAYS.to_string()),
            ("order", "ASC".to_owned()),
            ("adjust", adjust.to_owned()),
            ("dp", "4".to_owned()),
        ];
        let body = match self.get("/time_series", &question).await {
            Err(TwelveDataError::Refused(why)) if why.contains("No data is available") => {
                return Ok(fetch(b"", first, last, Vec::new(), Vec::new()));
            }
            other => other?,
        };
        let series: Series = serde_json::from_slice(&body).map_err(|e| bad(json_place(&e)))?;
        series.meta.fits(symbol, share.venue)?;
        let (bars, held) = read(series.values, first, last)?;
        Ok(fetch(&body, first, last, bars, held))
    }

    async fn get(
        &self,
        path: &str,
        question: &[(&str, String)],
    ) -> Result<Vec<u8>, TwelveDataError> {
        match self.get_once(path, question).await {
            // Other programs of the user may use the same key.
            Err(TwelveDataError::Busy) => {
                tokio::time::sleep(self.minute).await;
                self.get_once(path, question).await
            }
            done => done,
        }
    }

    async fn get_once(
        &self,
        path: &str,
        question: &[(&str, String)],
    ) -> Result<Vec<u8>, TwelveDataError> {
        let mut url = self
            .base
            .join(path)
            .map_err(|e| TwelveDataError::Network(e.to_string()))?;
        if !question.is_empty() {
            url.query_pairs_mut().extend_pairs(question);
        }
        self.take_turn().await;
        let found = self
            .http
            .get_as(Some(&self.header), url, MAX_RESPONSE_BYTES);
        let (status, body) = found.await?;
        let failure = serde_json::from_slice::<Failure>(&body).ok();
        let code = failure.as_ref().map_or(status.as_u16(), |f| f.code);
        if failure.is_none() && status.is_success() {
            return Ok(body);
        }
        let why = failure.map_or(String::new(), |failure| failure.message);
        let why = self.key.hide_in(&clean_text(&why));
        Err(match code {
            401 => TwelveDataError::BadKey,
            404 => TwelveDataError::UnknownShare,
            429 if why.contains("day") || why.contains("daily") => TwelveDataError::UsedUp,
            429 => TwelveDataError::Busy,
            500.. => TwelveDataError::Unavailable(code),
            _ if why.is_empty() => TwelveDataError::Refused(format!("HTTP {code}")),
            _ => TwelveDataError::Refused(why),
        })
    }

    /// Waits until fewer requests than allowed were sent in the last minute.
    async fn take_turn(&self) {
        let mut sent = self.sent.lock().await;
        if sent.len() >= A_MINUTE
            && let Some(oldest) = sent.pop_front()
        {
            tokio::time::sleep_until(oldest + self.minute).await;
        }
        sent.push_back(Instant::now());
    }
}

impl Meta {
    /// A symbol can stand for other shares elsewhere.
    fn fits(&self, symbol: &str, venue: Venue) -> Result<(), TwelveDataError> {
        let exchange = self.exchange.to_uppercase();
        let fits_venue = match venue {
            Venue::Nasdaq => !exchange.contains("NYSE"),
            Venue::Nyse => !exchange.contains("NASDAQ"),
            _ => true,
        };
        let fits = self.symbol.eq_ignore_ascii_case(symbol)
            && self.currency == "USD"
            && self.exchange_timezone == "America/New_York"
            && !exchange.contains("OTC")
            && fits_venue;
        if self.interval != "1day" {
            return Err(bad("its prices are not daily"));
        }
        let found = format!("{} on {} in {}", self.symbol, self.exchange, self.currency);
        fits.then_some(())
            .ok_or_else(|| TwelveDataError::OtherShare(clean_text(&found)))
    }
}

fn fetch(
    body: &[u8],
    first_day: Date,
    last_day: Date,
    bars: Vec<DailyBar>,
    held: Vec<HeldBar>,
) -> PriceFetch {
    PriceFetch {
        source: SourceKind::TwelveData,
        first_day,
        last_day,
        sha256: sha256_hex(body),
        byte_len: body.len() as u64,
        fetched_at: Timestamp::now(),
        bars,
        held,
    }
}

/// Gives the days oldest first. A day after the last one is not over yet and is
/// left out. Days with impossible prices are set aside.
fn read(
    values: Vec<Value>,
    first: Date,
    last: Date,
) -> Result<(Vec<DailyBar>, Vec<HeldBar>), TwelveDataError> {
    let mut bars = Vec::with_capacity(values.len());
    let mut held = Vec::new();
    let mut before = None;
    for value in values {
        let day = parse_date(&value.datetime).ok_or_else(|| bad("a price has no day"))?;
        if day < first {
            return Err(bad(format!("{day} is before {first}")));
        }
        if before.is_some_and(|before| before >= day) {
            return Err(bad(format!("{day} is not in its place")));
        }
        before = Some(day);
        if day > last {
            continue;
        }
        let price = |raw: &str| {
            Decimal::from_str_exact(raw)
                .map(|price| price.round_dp(4).normalize())
                .map_err(|_| bad(format!("a price on {day} is not a plain number")))
        };
        let volume = value.volume.as_deref().unwrap_or("0").parse();
        let bar = DailyBar {
            day,
            open: price(&value.open)?,
            high: price(&value.high)?,
            low: price(&value.low)?,
            close: price(&value.close)?,
            volume: volume.map_err(|_| bad(format!("the volume of {day} is not a number")))?,
        };
        match bar.problem() {
            None => bars.push(bar),
            Some(reason) => held.push(HeldBar {
                day,
                reason: reason.to_owned(),
            }),
        }
    }
    Ok((bars, held))
}
