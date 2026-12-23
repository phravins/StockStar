use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
    sync::Arc,
    time::Duration,
};

use jiff::{
    Timestamp,
    civil::{Date, Weekday},
};
use reqwest::{StatusCode, Url};
use rust_decimal::Decimal;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use stockstar_core::{DailyBar, HeldBar, PriceFetch, ShareId, SourceKind, clean_text, parse_date};
use thiserror::Error;
use tokio::task::JoinSet;

use super::splits::{self, Split};
use crate::{
    http::{Http, HttpError, Pace, json_place},
    local_file::sha256_hex,
};

const API: &str = "https://www.dolthub.com";
const DATABASE: &str = "/api/v1alpha1/post-no-preference/stocks/master";

/// One answer has a thousand rows at most.
const MOST_ROWS: usize = 1000;
/// Prices for so many shares take no longer than for one.
pub const MOST_SYMBOLS: usize = 10;
/// The server gives up after some fifty seconds, and it needs up to forty for
/// this many days.
const DAYS_PER_REQUEST: usize = 95;
/// How often one question may be cut in half when the server gives up on it.
const HALVINGS: u32 = 3;
/// Questions that are asked side by side. The service is free, so few of them.
const AT_ONCE: usize = 5;

/// A thousand days of ten shares have far fewer bytes.
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DoltHubError {
    #[error("DoltHub refused the request (HTTP {0})")]
    Refused(u16),
    #[error("DoltHub is not available now (HTTP {0}); try again later")]
    Unavailable(u16),
    #[error("DoltHub took too long to look up the prices; try again later")]
    TooSlow,
    #[error("cannot reach DoltHub: {0}")]
    Network(String),
    #[error("DoltHub sent a response that does not make sense: {0}")]
    BadResponse(String),
}

impl From<HttpError> for DoltHubError {
    fn from(error: HttpError) -> Self {
        match error {
            HttpError::Unavailable(status) => Self::Unavailable(status),
            HttpError::Network(reason) => Self::Network(reason),
            HttpError::TooLarge => Self::BadResponse("it is too large".to_owned()),
        }
    }
}

/// The connection to DoltHub. It holds the rate limit, so use one for the whole
/// program. Copies share the limit.
#[derive(Clone)]
pub struct DoltHub {
    http: Arc<Http>,
    base: Url,
}

#[derive(Deserialize)]
struct Answer<'a> {
    query_execution_status: String,
    #[serde(default)]
    query_execution_message: String,
    #[serde(borrow, default)]
    rows: Option<&'a RawValue>,
}

/// Numbers come as text, so they never pass through a floating point number.
#[derive(Deserialize)]
struct PriceRow {
    date: String,
    act_symbol: String,
    open: Option<String>,
    high: Option<String>,
    low: Option<String>,
    close: Option<String>,
    volume: Option<String>,
}

#[derive(Deserialize)]
struct SplitRow {
    act_symbol: String,
    ex_date: String,
    to_factor: String,
    for_factor: String,
}

/// The days that one question covers, with the first and last day between
/// which nothing is left out.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    first: Date,
    last: Date,
    days: Vec<Date>,
}

/// The prices of all shares in one block.
type Page = BTreeMap<String, PriceFetch>;

impl DoltHub {
    pub fn new() -> Result<Self, DoltHubError> {
        let pace = Pace {
            gap: Duration::from_millis(500),
            at_once: NonZeroU32::MIN,
            timeout: Duration::from_secs(90),
            first_wait: Duration::from_secs(2),
        };
        Self::connect(API, &pace)
    }

    /// Talks to a stand-in for DoltHub on this computer, for tests.
    pub fn for_tests(base: &str) -> Result<Self, DoltHubError> {
        Self::connect(base, &Pace::for_tests(Duration::from_millis(1)))
    }

    fn connect(base: &str, pace: &Pace) -> Result<Self, DoltHubError> {
        let base = Url::parse(base).and_then(|base| base.join(DATABASE));
        let base = base.map_err(|e| DoltHubError::Network(e.to_string()))?;
        let http = Arc::new(Http::new(&base, pace)?);
        Ok(Self { http, base })
    }

    /// The daily prices of up to [`MOST_SYMBOLS`] shares from the first to the
    /// last day, oldest first, on the scale of the last day. A share without
    /// any prices has pages without days.
    pub async fn daily_prices(
        &self,
        shares: &[ShareId],
        first: Date,
        last: Date,
    ) -> Result<BTreeMap<ShareId, Vec<PriceFetch>>, DoltHubError> {
        // Only letters, digits and dots, so they can stand in a question.
        let symbols: BTreeMap<&str, &ShareId> = shares
            .iter()
            .filter_map(|share| Some((share.us_symbol()?, share)))
            .take(MOST_SYMBOLS)
            .collect();
        let mut pages: BTreeMap<ShareId, Vec<PriceFetch>> = BTreeMap::new();
        if symbols.is_empty() || first > last {
            return Ok(pages);
        }
        let names: Vec<String> = symbols.keys().map(|name| format!("'{name}'")).collect();
        let names: Arc<str> = names.join(",").into();
        let mut waiting = blocks(first, last).into_iter().enumerate();
        let mut running = JoinSet::new();
        let mut done: BTreeMap<usize, Vec<Page>> = BTreeMap::new();
        loop {
            while running.len() < AT_ONCE
                && let Some((place, block)) = waiting.next()
            {
                let (client, names) = (self.clone(), Arc::clone(&names));
                running.spawn(async move { (place, client.pages(&names, block).await) });
            }
            let Some(finished) = running.join_next().await else {
                break;
            };
            let (place, page) = finished.map_err(|e| DoltHubError::Network(e.to_string()))?;
            done.insert(place, page?);
        }
        for page in done.into_values().flatten() {
            for (symbol, fetch) in page {
                if let Some(share) = symbols.get(symbol.as_str()) {
                    pages.entry((*share).clone()).or_default().push(fetch);
                }
            }
        }
        let splits = self.splits(&names).await?;
        for (share, pages) in &mut pages {
            let own = share.us_symbol().and_then(|symbol| splits.get(symbol));
            adjust(pages, own.map_or(&[], Vec::as_slice));
        }
        Ok(pages)
    }

    /// Asks for one block, in smaller parts if the server gives up on it.
    async fn pages(&self, names: &str, block: Block) -> Result<Vec<Page>, DoltHubError> {
        let mut waiting = vec![(block, HALVINGS)];
        let mut done = Vec::new();
        while let Some((block, halvings)) = waiting.pop() {
            match self.page(names, &block).await {
                Err(DoltHubError::TooSlow) if halvings > 0 => {
                    let (older, newer) = halves(block);
                    waiting.extend([(newer, halvings - 1), (older, halvings - 1)]);
                }
                page => done.push(page?),
            }
        }
        Ok(done)
    }

    async fn page(&self, names: &str, block: &Block) -> Result<Page, DoltHubError> {
        let days: Vec<String> = block.days.iter().map(|day| format!("'{day}'")).collect();
        let question = format!(
            "SELECT date, act_symbol, open, high, low, close, volume FROM ohlcv \
             WHERE act_symbol IN ({names}) AND date IN ({})",
            days.join(",")
        );
        let (body, rows) = self.ask::<PriceRow>(&question).await?;
        let sha256 = sha256_hex(&body);
        let fetched_at = Timestamp::now();
        let empty = |_| PriceFetch {
            source: SourceKind::DoltHub,
            first_day: block.first,
            last_day: block.last,
            sha256: sha256.clone(),
            byte_len: body.len() as u64,
            fetched_at,
            bars: Vec::new(),
            held: Vec::new(),
        };
        let names = names.split(',').map(|name| name.trim_matches('\''));
        let mut page: Page = names.map(|name| (name.to_owned(), empty(name))).collect();
        for row in rows {
            let day = parse_date(&row.date).filter(|day| block.days.contains(day));
            let day = day.ok_or_else(|| bad("it has a day that was not asked for"))?;
            let fetch = page.get_mut(&row.act_symbol);
            let fetch = fetch.ok_or_else(|| bad("it has a share that was not asked for"))?;
            match row.into_bar(day)? {
                Ok(bar) => fetch.bars.push(bar),
                Err(held) => fetch.held.push(held),
            }
        }
        for fetch in page.values_mut() {
            fetch.bars.sort_by_key(|bar| bar.day);
            fetch.held.sort_by_key(|held| held.day);
        }
        Ok(page)
    }

    async fn splits(&self, names: &str) -> Result<BTreeMap<String, Vec<Split>>, DoltHubError> {
        let question = format!(
            "SELECT act_symbol, ex_date, to_factor, for_factor FROM split \
             WHERE act_symbol IN ({names})"
        );
        let (_, rows) = self.ask::<SplitRow>(&question).await?;
        let mut splits: BTreeMap<String, Vec<Split>> = BTreeMap::new();
        for row in rows {
            let day = parse_date(&row.ex_date).ok_or_else(|| bad("a split has no day"))?;
            let factor = number(&row.to_factor)?.checked_div(number(&row.for_factor)?);
            let factor = factor.filter(|factor| *factor > Decimal::ZERO);
            let factor = factor.ok_or_else(|| bad("a split has a factor of zero"))?;
            let own = splits.entry(row.act_symbol).or_default();
            own.push(Split { day, factor });
        }
        Ok(splits)
    }

    /// Gives the answer as it came, and its rows.
    async fn ask<T: DeserializeOwned>(
        &self,
        question: &str,
    ) -> Result<(Vec<u8>, Vec<T>), DoltHubError> {
        let mut url = self.base.clone();
        url.query_pairs_mut().append_pair("q", question);
        let (status, body) = self.http.get(url, MAX_RESPONSE_BYTES).await?;
        if status != StatusCode::OK {
            return Err(DoltHubError::Refused(status.as_u16()));
        }
        let place = |e: serde_json::Error| DoltHubError::BadResponse(json_place(&e));
        let answer: Answer = serde_json::from_slice(&body).map_err(place)?;
        match answer.query_execution_status.as_str() {
            "Success" => {}
            // Some of the rows may be there, but not all of them.
            _ if answer.query_execution_message.contains("deadline") => {
                return Err(DoltHubError::TooSlow);
            }
            _ => {
                let mut message = clean_text(&answer.query_execution_message);
                message.truncate(message.floor_char_boundary(200));
                return Err(DoltHubError::BadResponse(message));
            }
        }
        let rows: Vec<T> = match answer.rows {
            Some(rows) => serde_json::from_str(rows.get()).map_err(place)?,
            None => Vec::new(),
        };
        if rows.len() >= MOST_ROWS {
            return Err(bad("it has so many rows that some can be missing"));
        }
        Ok((body, rows))
    }
}

impl PriceRow {
    /// Gives the prices, or the reason why they cannot be used.
    fn into_bar(self, day: Date) -> Result<Result<DailyBar, HeldBar>, DoltHubError> {
        let held = |reason: &str| {
            let reason = reason.to_owned();
            Ok(Err(HeldBar { day, reason }))
        };
        let (Some(open), Some(high), Some(low), Some(close)) =
            (&self.open, &self.high, &self.low, &self.close)
        else {
            return held("a price is missing");
        };
        let volume = self.volume.as_deref().map_or(Ok(Decimal::ZERO), number)?;
        let bar = DailyBar {
            day,
            open: number(open)?,
            high: number(high)?,
            low: number(low)?,
            close: number(close)?,
            volume: u64::try_from(volume).unwrap_or(0),
        };
        match bar.problem() {
            Some(reason) => held(reason),
            None => Ok(Ok(bar)),
        }
    }
}

fn number(raw: &str) -> Result<Decimal, DoltHubError> {
    let number = Decimal::from_str_exact(raw).map(|number| number.normalize());
    number.map_err(|_| bad("a number is not one"))
}

fn bad(reason: &str) -> DoltHubError {
    DoltHubError::BadResponse(reason.to_owned())
}

/// Splits count for all pages together.
fn adjust(pages: &mut [PriceFetch], own: &[Split]) {
    let mut bars: Vec<DailyBar> = pages.iter().flat_map(|page| page.bars.clone()).collect();
    splits::apply(&mut bars, own);
    bars.iter_mut().for_each(splits::round);
    let mut bars = bars.into_iter();
    for page in pages {
        let count = page.bars.len();
        page.bars = bars.by_ref().take(count).collect();
    }
}

/// The weekdays from the first to the last day in blocks, oldest first.
fn blocks(first: Date, last: Date) -> Vec<Block> {
    let is_weekday = |day: &Date| !matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday);
    let all = std::iter::successors(Some(first), |day| day.tomorrow().ok());
    let days: BTreeSet<Date> = all
        .take_while(|day| *day <= last)
        .filter(is_weekday)
        .collect();
    let days: Vec<Date> = days.into_iter().collect();
    let mut blocks: Vec<Block> = days
        .chunks(DAYS_PER_REQUEST)
        .map(|days| Block {
            first: days[0],
            last: days[days.len() - 1],
            days: days.to_vec(),
        })
        .collect();
    // Together they cover the whole range, weekends included.
    for index in 1..blocks.len() {
        blocks[index - 1].last = blocks[index].first.yesterday().unwrap_or(last);
    }
    if let Some(block) = blocks.first_mut() {
        block.first = first;
    }
    if let Some(block) = blocks.last_mut() {
        block.last = last;
    }
    blocks
}

fn halves(mut block: Block) -> (Block, Block) {
    let newer = block.days.split_off(block.days.len() / 2);
    let first = newer.first().copied().unwrap_or(block.last);
    let last = first.yesterday().unwrap_or(first);
    let newer = Block {
        first,
        last: block.last,
        days: newer,
    };
    block.last = last;
    (block, newer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_cover_every_day_once() {
        // From a Saturday to a Sunday.
        let (first, last) = (Date::constant(2025, 1, 4), Date::constant(2026, 3, 1));
        let blocks = blocks(first, last);
        assert_eq!(blocks.len(), 4);
        assert_eq!((blocks[0].first, blocks[3].last), (first, last));
        for pair in blocks.windows(2) {
            assert_eq!(pair[0].last.tomorrow().unwrap(), pair[1].first);
        }
        assert!(
            blocks
                .iter()
                .all(|block| block.days.len() <= DAYS_PER_REQUEST)
        );
        assert_eq!(blocks[0].days[0], Date::constant(2025, 1, 6));
        let (older, newer) = halves(blocks[0].clone());
        assert_eq!(older.last.tomorrow().unwrap(), newer.first);
        assert_eq!([older.days, newer.days].concat(), blocks[0].days);
        assert!(super::blocks(first, first).is_empty());
    }
}
