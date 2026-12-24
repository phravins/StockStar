use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
    sync::Arc,
    time::{Duration, Instant},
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
    http::{Http, HttpError, Pace, USUAL_TRIES, json_place},
    local_file::sha256_hex,
};

const API: &str = "https://www.dolthub.com";
const DATABASE: &str = "/api/v1alpha1/post-no-preference/stocks/master";

/// One answer has a thousand rows at most.
const MOST_ROWS: usize = 1000;
/// Prices for so many shares hardly take longer than for one.
pub const MOST_SYMBOLS: usize = 10;
/// The server gives up after some fifty seconds. Whether that is enough
/// depends more on how busy it is than on the question.
const DAYS_PER_REQUEST: usize = 95;
/// How often the same days are asked for when the server gives up on them.
const TRIES: u32 = 5;
/// Questions for so few days are not cut any further.
const FEW_DAYS: usize = 5;
/// After this time no more questions are asked, and what came is used.
const PATIENCE: Duration = Duration::from_secs(600);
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

impl DoltHubError {
    /// Whether the same question can have an answer later.
    fn may_pass(&self) -> bool {
        matches!(
            self,
            Self::TooSlow | Self::Unavailable(_) | Self::Network(_)
        )
    }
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
    patience: Duration,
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
    /// Earlier days on which an answer that was cut off had no price for some
    /// share, with the shares that had one. There was a holiday, or a share
    /// was not traded, which is made sure by asking again.
    doubtful: BTreeMap<Date, BTreeSet<String>>,
}

/// The rows of an answer, in their order.
enum Rows<T> {
    All(Vec<T>),
    /// The server gave up after these.
    Some(Vec<T>),
}

/// The prices of all shares in one block.
type Page = BTreeMap<String, PriceFetch>;

/// The last day of a block that the server did not give, and why.
type Gap = (Date, DoltHubError);

/// The prices that DoltHub gave.
#[derive(Debug, Clone)]
pub struct Found {
    pub pages: BTreeMap<ShareId, Vec<PriceFetch>>,
    /// The splits that these prices were adjusted for, oldest first.
    pub splits: BTreeMap<ShareId, Vec<Split>>,
    /// From this day on nothing is missing.
    pub since: Date,
    /// Why there are no prices before `since`, if they were asked for too.
    pub trouble: Option<DoltHubError>,
}

impl DoltHub {
    pub fn new() -> Result<Self, DoltHubError> {
        let pace = Pace {
            gap: Duration::from_millis(500),
            at_once: NonZeroU32::MIN,
            timeout: Duration::from_secs(90),
            first_wait: Duration::from_secs(2),
            tries: USUAL_TRIES,
            limit_is_an_answer: false,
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
        Ok(Self {
            http,
            base,
            patience: PATIENCE,
        })
    }

    /// Asks no more questions about prices after this time.
    #[must_use]
    pub fn with_patience(self, patience: Duration) -> Self {
        Self { patience, ..self }
    }

    /// The daily prices of up to [`MOST_SYMBOLS`] shares from the first to the
    /// last day, oldest first. They are on the scale of the last day, or on the
    /// one of the `stored` prices, if later splits explain the difference.
    ///
    /// A share without any prices has pages without days. When the service
    /// gives up on some days, the later ones are still good.
    pub async fn daily_prices(
        &self,
        shares: &[ShareId],
        first: Date,
        last: Date,
        stored: &BTreeMap<ShareId, Vec<DailyBar>>,
    ) -> Result<Found, DoltHubError> {
        // Only letters, digits and dots, so they can stand in a question.
        let symbols: BTreeMap<&str, &ShareId> = shares
            .iter()
            .filter_map(|share| Some((share.us_symbol()?, share)))
            .take(MOST_SYMBOLS)
            .collect();
        let mut found = Found {
            pages: BTreeMap::new(),
            splits: BTreeMap::new(),
            since: first,
            trouble: None,
        };
        if symbols.is_empty() || first > last {
            return Ok(found);
        }
        let names: Vec<String> = symbols.keys().map(|name| format!("'{name}'")).collect();
        let names: Arc<str> = names.join(",").into();
        let (pages, splits) =
            tokio::join!(self.pages(&names, first, last), self.patient_splits(&names));
        let (pages, gap) = pages?;
        let splits = splits?;
        if let Some((day, trouble)) = gap {
            if day >= last {
                return Err(trouble);
            }
            found.since = day.tomorrow().unwrap_or(last);
            found.trouble = Some(trouble);
        }
        for (symbol, fetch) in pages.into_iter().flatten() {
            if let Some(share) = symbols.get(symbol.as_str()) {
                let pages = found.pages.entry((*share).clone()).or_default();
                pages.push(fetch);
            }
        }
        for (share, pages) in &mut found.pages {
            let own = share.us_symbol().and_then(|symbol| splits.get(symbol));
            let stored = stored.get(share).map_or(&[][..], Vec::as_slice);
            let counted = adjust(pages, own.map_or(&[], Vec::as_slice), stored);
            found.splits.insert(share.clone(), counted);
        }
        Ok(found)
    }

    /// Asks for all days, the newest first. Gives the pages, oldest first, that
    /// reach up to the last day without a gap, and the last day of the gap
    /// before them with its reason, if there is one.
    async fn pages(
        &self,
        names: &Arc<str>,
        first: Date,
        last: Date,
    ) -> Result<(Vec<Page>, Option<Gap>), DoltHubError> {
        let blocks = blocks(first, last).into_iter();
        // The last one is taken first.
        let mut waiting: Vec<(Block, u32)> = blocks.map(|block| (block, TRIES)).collect();
        let mut running = JoinSet::new();
        let mut done: BTreeMap<Date, Page> = BTreeMap::new();
        let mut gap: Option<Gap> = None;
        let start = Instant::now();
        loop {
            while running.len() < AT_ONCE
                && let Some((block, tries)) = waiting.pop()
            {
                if gap.as_ref().is_some_and(|(day, _)| block.last < *day) {
                    continue;
                }
                if start.elapsed() >= self.patience {
                    widen(&mut gap, block.last, DoltHubError::TooSlow);
                    continue;
                }
                let (client, names) = (self.clone(), Arc::clone(names));
                running.spawn(async move {
                    let page = client.page(&names, &block).await;
                    (block, tries, page)
                });
            }
            let Some(finished) = running.join_next().await else {
                break;
            };
            let (block, tries, page) =
                finished.map_err(|e| DoltHubError::Network(e.to_string()))?;
            match page {
                Ok((page, rest)) => {
                    done.insert(block.first, page);
                    waiting.extend(rest.map(|rest| (rest, TRIES)));
                }
                Err(DoltHubError::TooSlow) if tries > 1 => {
                    waiting.extend(parts(block).into_iter().map(|part| (part, tries - 1)));
                }
                Err(error) if error.may_pass() => widen(&mut gap, block.last, error),
                Err(error) => return Err(error),
            }
        }
        if let Some((day, _)) = &gap {
            done.retain(|start, _| start > day);
        }
        Ok((done.into_values().collect(), gap))
    }

    /// Asks for one block. Gives its prices, and what is left of the block if
    /// the server gave up before the end.
    async fn page(
        &self,
        names: &str,
        block: &Block,
    ) -> Result<(Page, Option<Block>), DoltHubError> {
        let days = block.doubtful.keys().chain(&block.days);
        let days: Vec<String> = days.map(|day| format!("'{day}'")).collect();
        let question = format!(
            "SELECT date, act_symbol, open, high, low, close, volume FROM ohlcv \
             WHERE act_symbol IN ({names}) AND date IN ({})",
            days.join(",")
        );
        let (body, rows) = self.ask::<PriceRow>(&question).await?;
        let (rows, is_whole) = match rows {
            Rows::All(rows) => (rows, true),
            Rows::Some(rows) => (rows, false),
        };
        let mut dated = Vec::new();
        for row in rows {
            let day = parse_date(&row.date).ok_or_else(|| bad("a price has no day"))?;
            if let Some(known) = block.doubtful.get(&day) {
                if known.contains(&row.act_symbol) {
                    continue;
                }
                return Err(bad("it has prices that an earlier answer left out"));
            }
            if !block.days.contains(&day) {
                return Err(bad("it has a day that was not asked for"));
            }
            dated.push((day, row));
        }
        let (block, rest) = if is_whole {
            (block.clone(), None)
        } else {
            let (done, rest) = finished_days(block, &dated).ok_or(DoltHubError::TooSlow)?;
            dated.retain(|(day, _)| *day <= done.last);
            (done, Some(rest))
        };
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
        for (day, row) in dated {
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
        Ok((page, rest))
    }

    async fn patient_splits(
        &self,
        names: &str,
    ) -> Result<BTreeMap<String, Vec<Split>>, DoltHubError> {
        for _ in 1..TRIES {
            match self.splits(names).await {
                Err(DoltHubError::TooSlow) => {}
                done => return done,
            }
        }
        self.splits(names).await
    }

    async fn splits(&self, names: &str) -> Result<BTreeMap<String, Vec<Split>>, DoltHubError> {
        let question = format!(
            "SELECT act_symbol, ex_date, to_factor, for_factor FROM split \
             WHERE act_symbol IN ({names})"
        );
        let (_, rows) = self.ask::<SplitRow>(&question).await?;
        let Rows::All(rows) = rows else {
            return Err(DoltHubError::TooSlow);
        };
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
    ) -> Result<(Vec<u8>, Rows<T>), DoltHubError> {
        let mut url = self.base.clone();
        url.query_pairs_mut().append_pair("q", question);
        let (status, body) = self.http.get(url, MAX_RESPONSE_BYTES).await?;
        if status != StatusCode::OK {
            return Err(DoltHubError::Refused(status.as_u16()));
        }
        let place = |e: serde_json::Error| DoltHubError::BadResponse(json_place(&e));
        let answer: Answer = serde_json::from_slice(&body).map_err(place)?;
        let is_whole = match answer.query_execution_status.as_str() {
            "Success" => true,
            _ if answer.query_execution_message.contains("deadline") => false,
            _ => {
                let mut message = clean_text(&answer.query_execution_message);
                message.truncate(message.floor_char_boundary(200));
                return Err(DoltHubError::BadResponse(message));
            }
        };
        let rows: Vec<T> = match answer.rows {
            Some(rows) => serde_json::from_str(rows.get()).map_err(place)?,
            None => Vec::new(),
        };
        if rows.len() >= MOST_ROWS {
            return Err(bad("it has so many rows that some can be missing"));
        }
        let rows = if is_whole {
            Rows::All(rows)
        } else {
            Rows::Some(rows)
        };
        Ok((body, rows))
    }
}

/// Notes that the days up to this one are missing.
fn widen(gap: &mut Option<Gap>, last: Date, error: DoltHubError) {
    if gap.as_ref().is_none_or(|(day, _)| *day < last) {
        *gap = Some((last, error));
    }
}

/// Cuts a block where an answer was cut off. The rows come in the order of
/// their days, so all days before the last one are finished. Gives `None` when
/// not even one is.
fn finished_days(block: &Block, rows: &[(Date, PriceRow)]) -> Option<(Block, Block)> {
    let (last, _) = rows.last()?;
    if !rows.is_sorted_by_key(|(day, _)| *day) || *last == block.days[0] {
        return None;
    }
    let (done, rest): (Vec<Date>, Vec<Date>) = block.days.iter().partition(|day| *day < last);
    // A share that had prices before must have one, unless there was no trading.
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut doubtful = BTreeMap::new();
    for day in &done {
        let here = rows.iter().filter(|(other, _)| other == day);
        let here: BTreeSet<&str> = here.map(|(_, row)| row.act_symbol.as_str()).collect();
        if here.is_empty() || !seen.is_subset(&here) {
            doubtful.insert(*day, here.iter().map(|&name| name.to_owned()).collect());
        }
        seen.extend(here);
    }
    let rest = Block {
        first: *last,
        last: block.last,
        days: rest,
        doubtful,
    };
    let done = Block {
        first: block.first,
        last: last.yesterday().ok()?,
        days: done,
        doubtful: BTreeMap::new(),
    };
    Some((done, rest))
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

/// Splits count for all pages together. Gives those that counted.
fn adjust(pages: &mut [PriceFetch], own: &[Split], stored: &[DailyBar]) -> Vec<Split> {
    let mut bars: Vec<DailyBar> = pages.iter().flat_map(|page| page.bars.clone()).collect();
    let counted = splits::apply(&mut bars, own);
    splits::to_scale_of(stored, &mut bars, own);
    bars.iter_mut().for_each(splits::round);
    let mut bars = bars.into_iter();
    for page in pages {
        let count = page.bars.len();
        page.bars = bars.by_ref().take(count).collect();
    }
    counted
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
            doubtful: BTreeMap::new(),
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

/// Cuts a block in two, the older part first. A short one stays as it is.
fn parts(mut block: Block) -> Vec<Block> {
    if block.days.len() <= FEW_DAYS {
        return vec![block];
    }
    let days = block.days.split_off(block.days.len() / 2);
    let newer = Block {
        first: days[0],
        last: block.last,
        days,
        doubtful: BTreeMap::new(),
    };
    block.last = newer.first.yesterday().unwrap_or(newer.first);
    vec![block, newer]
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
        let halves = parts(blocks[0].clone());
        assert_eq!(halves[0].last.tomorrow().unwrap(), halves[1].first);
        assert_eq!((halves[0].first, halves[1].last), (first, blocks[0].last));
        let days: Vec<&[Date]> = halves.iter().map(|part| part.days.as_slice()).collect();
        assert_eq!(days.concat(), blocks[0].days);
        // A few days are not cut any further.
        let mut few = halves[0].clone();
        few.days.truncate(FEW_DAYS + 1);
        assert_eq!(parts(few.clone()).len(), 2);
        few.days.truncate(FEW_DAYS);
        assert_eq!(parts(few.clone()), [few]);
        assert!(super::blocks(first, first).is_empty());
    }
}
