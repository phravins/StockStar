#![allow(clippy::unwrap_used)]

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

use jiff::civil::Date;
use stockstar_core::{Listing, PriceFetch, SourceKind, Venue};
use stockstar_sources::{
    key::Key,
    twelvedata::{TwelveData, TwelveDataError},
};

#[path = "support/fake_server.rs"]
mod fake_server;
use fake_server::FakeServer;

const KEY: &str = "made-up-key";
const MINUTE: Duration = Duration::from_millis(300);

fn share(venue: Venue) -> Listing {
    Listing {
        id: "US:EXMP".parse().unwrap(),
        symbol: "EXMP".into(),
        name: "EXAMPLE CORP".into(),
        venue,
        small: false,
        bse_code: None,
        cik: None,
    }
}

fn client(address: &str) -> TwelveData {
    TwelveData::for_tests(address, Key::new(KEY).unwrap(), MINUTE).unwrap()
}

fn day(raw: &str) -> Date {
    raw.parse().unwrap()
}

/// An answer with these fields of the share and these days.
fn answer(meta: &str, values: &str) -> String {
    format!(r#"{{"meta":{{{meta}}},"values":[{values}],"status":"ok"}}"#)
}

const META: &str = r#""symbol":"EXMP","interval":"1day","currency":"USD","exchange_timezone":"America/New_York","exchange":"NASDAQ","mic_code":"XNGS","type":"Common Stock""#;

fn value(day: &str, [open, high, low, close]: [&str; 4]) -> String {
    format!(
        r#"{{"datetime":"{day}","open":"{open}","high":"{high}","low":"{low}","close":"{close}","volume":"1200"}}"#
    )
}

async fn prices(server: &FakeServer, venue: Venue) -> Result<Vec<PriceFetch>, TwelveDataError> {
    let client = client(&server.address);
    client
        .daily_prices(&share(venue), day("2025-06-02"), day("2025-06-04"))
        .await
}

#[tokio::test]
async fn one_request_gives_exact_prices_without_the_unfinished_day() {
    let values = [
        value("2025-06-02", ["10.1000", "10.5", "10", "10.25"]),
        value("2025-06-03", ["10.329999", "10.5", "10", "9.5"]),
        value("2025-06-04", ["10.329999", "10.5", "10", "10.4"]),
        value("2025-06-05", ["10.4", "10.5", "10", "10.1"]),
    ];
    let body = answer(META, &values.join(","));
    let server = FakeServer::start(move |_| (200, body.clone().into())).await;
    let fetches = prices(&server, Venue::Nasdaq).await.unwrap();
    let bars: Vec<String> = fetches[0]
        .bars
        .iter()
        .map(|bar| format!("{} {} {}", bar.day, bar.open, bar.close))
        .collect();
    // The second day closed below its low, and the last one is not over.
    assert_eq!(bars, ["2025-06-02 10.1 10.25", "2025-06-04 10.33 10.4"]);
    assert_eq!(fetches[0].held[0].day, day("2025-06-03"));
    assert_eq!(fetches[0].source, SourceKind::TwelveData);
    assert_eq!(fetches[0].bars[0].volume, 1200);
    // The key is in a header, and never in the address.
    assert_eq!(server.take_tokens(), ["apikey made-up-key"]);
    let requests = server.take_requests();
    assert_eq!(requests.len(), 1);
    assert!(!requests[0].contains(KEY));
    for part in [
        "symbol=EXMP",
        "start_date=2025-06-02",
        "end_date=2025-06-05",
    ] {
        assert!(requests[0].contains(part), "{}", requests[0]);
    }
}

#[tokio::test]
async fn prices_of_another_share_are_refused() {
    let day = value("2025-06-02", ["10", "10", "10", "10"]);
    let changes = [
        ("EXMP", "OTHR"),
        ("USD", "EUR"),
        ("NASDAQ", "NYSE"),
        ("NASDAQ", "OTC"),
        ("America/New_York", "Europe/Berlin"),
    ];
    for (from, to) in changes {
        let body = answer(&META.replace(from, to), &day);
        let server = FakeServer::start(move |_| (200, body.clone().into())).await;
        let error = prices(&server, Venue::Nasdaq).await.unwrap_err();
        assert!(matches!(error, TwelveDataError::OtherShare(_)), "{to}");
        assert!(error.is_about_the_share());
    }
    let body = answer(&META.replace("1day", "1week"), &day);
    let server = FakeServer::start(move |_| (200, body.clone().into())).await;
    let error = prices(&server, Venue::Nasdaq).await.unwrap_err();
    assert!(matches!(error, TwelveDataError::BadResponse(_)));
}

#[tokio::test]
async fn errors_are_told_apart_and_never_show_the_key() {
    let failure =
        |code: u16, text: &str| format!(r#"{{"code":{code},"message":"{text}","status":"error"}}"#);
    let cases = [
        (401, failure(401, "wrong"), TwelveDataError::BadKey, 1),
        // The service also sends errors with the status 200.
        (200, failure(404, "none"), TwelveDataError::UnknownShare, 1),
        (
            429,
            failure(429, "You have run out of API credits for the day."),
            TwelveDataError::UsedUp,
            1,
        ),
        (
            429,
            failure(
                429,
                "You have run out of API credits for the current minute.",
            ),
            TwelveDataError::Busy,
            2,
        ),
        (
            403,
            failure(403, "made-up-key may not see this"),
            TwelveDataError::Refused("(your key) may not see this".into()),
            1,
        ),
    ];
    for (status, body, expected, count) in cases {
        let server = FakeServer::start(move |_| (status, body.clone().into())).await;
        let error = prices(&server, Venue::Nyse).await.unwrap_err();
        assert!(!format!("{error} {error:?}").contains(KEY));
        assert_eq!(error, expected);
        assert_eq!(server.take_requests().len(), count);
    }
    // Nothing listens there.
    let error = client("http://127.0.0.1:9").try_key().await.unwrap_err();
    assert!(matches!(error, TwelveDataError::Network(_)), "{error:?}");
    assert!(!format!("{error} {error:?}").contains(KEY));
}

#[tokio::test]
async fn days_without_prices_are_no_error() {
    let body = r#"{"code":400,"message":"No data is available on the specified dates. Try setting different start/end dates.","status":"error"}"#;
    let server = FakeServer::start(move |_| (400, body.into())).await;
    let fetches = prices(&server, Venue::Nasdaq).await.unwrap();
    assert!(fetches.len() == 1 && fetches[0].bars.is_empty());
}

#[tokio::test]
async fn a_key_is_tried() {
    let usage = r#"{"current_usage":1,"plan_limit":8,"plan_category":"basic"}"#;
    let server = FakeServer::start(move |_| (200, usage.into())).await;
    client(&server.address).try_key().await.unwrap();
    assert_eq!(server.take_requests(), ["/api_usage"]);
}

#[tokio::test]
async fn no_more_than_eight_requests_go_out_in_a_minute() {
    let count = AtomicU32::new(0);
    let server = FakeServer::start(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        (200, r#"{"plan_limit":8}"#.into())
    })
    .await;
    let client = client(&server.address);
    let start = Instant::now();
    for _ in 0..8 {
        client.try_key().await.unwrap();
    }
    assert!(start.elapsed() < MINUTE, "{:?}", start.elapsed());
    client.try_key().await.unwrap();
    assert!(start.elapsed() >= MINUTE);
    assert_eq!(server.take_requests().len(), 9);
}

#[tokio::test]
async fn the_last_split_shows_in_the_prices_that_were_paid() {
    let days = ["2025-06-02", "2025-06-03", "2025-06-04"];
    let series = |closes: [&str; 3]| {
        let values = days
            .iter()
            .zip(closes)
            .map(|(day, close)| value(day, [close; 4]));
        answer(META, &values.collect::<Vec<_>>().join(","))
    };
    // Four for one on the third, and later no more.
    let split = [
        series(["10", "10.5", "10.4"]),
        series(["40", "10.5", "10.4"]),
    ];
    let server = FakeServer::start(move |path| {
        let body = &split[usize::from(path.contains("adjust=none"))];
        (200, body.clone().into())
    })
    .await;
    let fetches = prices(&server, Venue::Nasdaq).await.unwrap();
    let share = share(Venue::Nasdaq);
    let found = client(&server.address)
        .last_split(&share, &fetches[0].bars)
        .await;
    assert_eq!(found.unwrap(), Some(day("2025-06-03")));
    // Without a split both series are the same.
    let same = series(["10", "10.5", "10.4"]);
    let server = FakeServer::start(move |_| (200, same.clone().into())).await;
    let found = client(&server.address)
        .last_split(&share, &fetches[0].bars)
        .await;
    assert_eq!(found.unwrap(), None);
}
