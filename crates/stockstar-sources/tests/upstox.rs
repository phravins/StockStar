#![allow(clippy::unwrap_used)]

#[path = "support/fake_server.rs"]
mod fake_server;

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

use fake_server::FakeServer;
use jiff::civil::Date;
use stockstar_core::{Isin, PriceFetch};
use stockstar_sources::upstox::{Exchange, Upstox, UpstoxError};

const NO_PRICES: &str = r#"{"status":"success","data":{"candles":[]}}"#;
const NO_GAP: Duration = Duration::from_millis(1);

fn share() -> Isin {
    "INE0SYNTH010".parse().unwrap()
}

fn day(raw: &str) -> Date {
    raw.parse().unwrap()
}

async fn prices(
    server: &FakeServer,
    gap: Duration,
    [first, last]: [&str; 2],
) -> Result<Vec<PriceFetch>, UpstoxError> {
    let upstox = Upstox::for_tests(&server.address, gap).unwrap();
    upstox
        .daily_prices(Exchange::Nse, &share(), day(first), day(last))
        .await
}

const TWO_DAYS: [&str; 2] = ["2025-01-01", "2025-01-02"];

#[tokio::test]
async fn reads_prices_and_records_where_they_came_from() {
    let body = r#"{"status":"success","data":{"candles":[["2025-01-02T00:00:00+05:30",10.5,12,9,11,5,0]]}}"#;
    let server = FakeServer::start(move |_| (200, body.into())).await;
    let fetches = prices(&server, NO_GAP, TWO_DAYS).await.unwrap();
    assert_eq!(
        server.take_requests(),
        ["/v3/historical-candle/NSE_EQ%7CINE0SYNTH010/days/1/2025-01-02/2025-01-01"]
    );
    assert_eq!(fetches.len(), 1);
    assert_eq!(
        (fetches[0].first_day, fetches[0].last_day),
        (day(TWO_DAYS[0]), day(TWO_DAYS[1]))
    );
    assert_eq!(
        (fetches[0].byte_len, fetches[0].sha256.len()),
        (body.len() as u64, 64)
    );
    assert_eq!(fetches[0].bars[0].open.to_string(), "10.5");
}

#[tokio::test]
async fn long_ranges_are_paged_and_rate_limited() {
    let server = FakeServer::start(|_| (200, NO_PRICES.into())).await;
    let started = Instant::now();
    let gap = Duration::from_millis(200);
    prices(&server, gap, ["2000-02-29", "2025-12-31"])
        .await
        .unwrap();
    assert!(
        started.elapsed() >= gap * 2 - Duration::from_millis(20),
        "{:?}",
        started.elapsed()
    );
    let requests = server.take_requests();
    let ranges: Vec<_> = requests
        .iter()
        .map(|path| path.split("/1/").nth(1).unwrap())
        .collect();
    // Last day first. No page is longer than ten years, and none leaves a gap.
    assert_eq!(
        ranges,
        [
            "2010-02-27/2000-02-29",
            "2020-02-27/2010-02-28",
            "2025-12-31/2020-02-28"
        ]
    );
}

#[tokio::test]
async fn a_busy_server_is_asked_again_but_not_for_ever() {
    let count = AtomicU32::new(0);
    let server = FakeServer::start(move |_| match count.fetch_add(1, Ordering::SeqCst) {
        0 => (429, Vec::new()),
        1 => (503, Vec::new()),
        _ => (200, NO_PRICES.into()),
    })
    .await;
    assert!(prices(&server, NO_GAP, TWO_DAYS).await.is_ok());
    assert_eq!(server.take_requests().len(), 3);

    let server = FakeServer::start(|_| (503, Vec::new())).await;
    assert_eq!(
        prices(&server, NO_GAP, TWO_DAYS).await,
        Err(UpstoxError::Unavailable(503))
    );
    assert_eq!(server.take_requests().len(), 4);
}

#[tokio::test]
async fn refusals_are_not_repeated() {
    // The first body is what Upstox sends for an unknown ISIN.
    let unknown = r#"{"status":"error","errors":[{"errorCode":"UDAPI100011","message":"Invalid Instrument key","propertyPath":null}]}"#;
    let range = r#"{"status":"error","errors":[{"errorCode":"UDAPI1148","message":"Invalid\u001b[31m date range"}]}"#;
    let refused = UpstoxError::Refused {
        code: "UDAPI1148".into(),
        message: "Invalid[31m date range".into(),
    };
    let cases = [
        (400, unknown, UpstoxError::UnknownShare),
        (400, range, refused),
        (302, "", UpstoxError::BadResponse("HTTP 302 Found".into())),
        (
            200,
            "<html>",
            UpstoxError::BadResponse("line 1, column 1: Syntax".into()),
        ),
    ];
    for (status, body, expected) in cases {
        let server = FakeServer::start(move |_| (status, body.into())).await;
        assert_eq!(prices(&server, NO_GAP, TWO_DAYS).await, Err(expected));
        assert_eq!(server.take_requests().len(), 1);
    }
}

#[tokio::test]
async fn other_addresses_must_use_https() {
    let upstox = Upstox::for_tests("http://api.upstox.com", NO_GAP).unwrap();
    let result = upstox
        .daily_prices(Exchange::Nse, &share(), day(TWO_DAYS[0]), day(TWO_DAYS[1]))
        .await;
    assert!(matches!(result, Err(UpstoxError::Network(_))));
}

#[tokio::test]
async fn todays_price_is_only_the_one_of_today() {
    let body = r#"{"status":"success","data":{"candles":[["2025-01-02T00:00:00+05:30",10.5,12,9,11,5,0]]}}"#;
    let server = FakeServer::start(move |_| (200, body.into())).await;
    let upstox = Upstox::for_tests(&server.address, NO_GAP).unwrap();
    let bar = upstox
        .today(Exchange::Bse, &share(), day("2025-01-02"))
        .await;
    assert_eq!(bar.unwrap().unwrap().close.to_string(), "11");
    assert_eq!(
        server.take_requests(),
        ["/v3/historical-candle/intraday/BSE_EQ%7CINE0SYNTH010/days/1"]
    );
    // On a holiday it still has the prices of the day before.
    let bar = upstox
        .today(Exchange::Bse, &share(), day("2025-01-03"))
        .await;
    assert_eq!(bar.unwrap(), None);
}
