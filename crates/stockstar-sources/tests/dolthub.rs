#![allow(clippy::unwrap_used)]

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
    time::Duration,
};

use jiff::civil::Date;
use stockstar_core::{DailyBar, ShareId, SourceKind};
use stockstar_sources::dolthub::{DoltHub, DoltHubError};

#[path = "support/fake_server.rs"]
mod fake_server;
use fake_server::FakeServer;

fn day(raw: &str) -> Date {
    raw.parse().unwrap()
}

fn shares(symbols: &[&str]) -> Vec<ShareId> {
    let shares = symbols.iter().map(|symbol| ShareId::us(symbol).unwrap());
    shares.collect()
}

fn success(rows: &[String]) -> (u16, Vec<u8>) {
    let rows = rows.join(",");
    let text = format!(
        r#"{{"query_execution_status":"Success","query_execution_message":"","rows":[{rows}]}}"#
    );
    (200, text.into())
}

fn row(symbol: &str, day: &str, close: &str) -> String {
    format!(
        r#"{{"date":"{day}","act_symbol":"{symbol}","open":"{close}","high":"{close}","low":"{close}","close":"{close}","volume":"10"}}"#
    )
}

/// The rows whose day is in the question.
fn asked(path: &str, rows: &[(&str, &str, &str)]) -> (u16, Vec<u8>) {
    let rows = rows.iter().filter(|(_, day, _)| path.contains(day));
    success(&rows.map(|(s, d, c)| row(s, d, c)).collect::<Vec<_>>())
}

#[tokio::test]
async fn several_shares_come_in_one_answer() {
    let server = FakeServer::start(|path| {
        assert!(path.starts_with("/api/v1alpha1/post-no-preference/stocks/master?q=SELECT"));
        if path.contains("split") {
            return success(&[
                r#"{"act_symbol":"ONE","ex_date":"2025-06-04","to_factor":"4.00000","for_factor":"1.00000"}"#.into(),
            ]);
        }
        assert!(path.contains("%27ONE%27") && path.contains("%27TWO.B%27"), "{path}");
        asked(path, &[
            ("ONE", "2025-06-04", "101"),
            ("ONE", "2025-06-03", "400"),
            ("ONE", "2024-06-03", "200"),
            ("TWO.B", "2025-06-04", "7.5"),
            ("TWO.B", "2025-06-03", "0"),
        ])
    })
    .await;
    let source = DoltHub::for_tests(&server.address).unwrap();
    let (first, last) = (day("2024-06-01"), day("2025-06-04"));
    let wanted = shares(&["TWO.B", "ONE", "NONE"]);
    let found = source
        .daily_prices(&wanted, first, last, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!((found.since, found.trouble), (first, None));
    let prices = found.pages;
    let closes = |symbol: &str| -> Vec<String> {
        let pages = &prices[&ShareId::us(symbol).unwrap()];
        assert_eq!(
            (pages[0].first_day, pages[pages.len() - 1].last_day),
            (first, last)
        );
        let bars = pages.iter().flat_map(|page| &page.bars);
        bars.map(|bar| format!("{} {} {}", bar.day, bar.close, bar.volume))
            .collect()
    };
    // The split counts for all older days, in whichever answer they came.
    assert_eq!(
        closes("ONE"),
        ["2024-06-03 50 40", "2025-06-03 100 40", "2025-06-04 101 10"]
    );
    assert_eq!(closes("TWO.B"), ["2025-06-04 7.5 10"]);
    assert!(closes("NONE").is_empty());
    let pages = &prices[&ShareId::us("TWO.B").unwrap()];
    assert_eq!(pages[pages.len() - 1].held.len(), 1);
    assert_eq!(pages[0].source, SourceKind::DoltHub);
    // Three questions for prices and one for splits.
    assert_eq!(server.take_requests().len(), 4);
}

/// Some rows can come with it, but not all of them.
fn too_slow() -> (u16, Vec<u8>) {
    let text = r#"{"query_execution_status":"Error","query_execution_message":"query error: context deadline exceeded","rows":[]}"#;
    (200, text.into())
}

#[tokio::test]
async fn a_question_that_takes_too_long_is_cut() {
    let server = FakeServer::start(|path| {
        if path.contains("split") {
            return success(&[]);
        }
        if path.matches("%272025-").count() > 20 {
            return too_slow();
        }
        asked(
            path,
            &[("ONE", "2025-06-02", "5"), ("ONE", "2025-09-01", "6")],
        )
    })
    .await;
    let source = DoltHub::for_tests(&server.address).unwrap();
    let (first, last) = (day("2025-06-01"), day("2025-09-01"));
    let one = shares(&["ONE"]);
    let prices = source
        .daily_prices(&one, first, last, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!((prices.since, prices.trouble), (first, None));
    let pages = &prices.pages[&one[0]];
    assert_eq!(pages.len(), 4);
    let days: Vec<Date> = pages
        .iter()
        .flat_map(|page| &page.bars)
        .map(|bar| bar.day)
        .collect();
    assert_eq!(days, [day("2025-06-02"), day("2025-09-01")]);
    for pair in pages.windows(2) {
        assert_eq!(pair[0].last_day.tomorrow().unwrap(), pair[1].first_day);
    }
}

/// The first rows of the answer, after which the server gave up.
fn cut_off(rows: &[String]) -> (u16, Vec<u8>) {
    let (status, body) = success(rows);
    let text = String::from_utf8(body).unwrap();
    let message = r#""query_execution_message":"query error: context deadline exceeded""#;
    let text = text
        .replace("Success", "Error")
        .replace(r#""query_execution_message":"""#, message);
    (status, text.into())
}

/// Prices of ONE and TWO on every weekday, but none on the holiday 4 July, and
/// none of TWO from 16 July on.
fn both_shares(path: &str) -> Vec<String> {
    let mut rows = Vec::new();
    for day in day("2025-06-02").series(jiff::ToSpan::days(1)).take(90) {
        let name = day.to_string();
        if !path.contains(&name) || name == "2025-07-04" {
            continue;
        }
        rows.push(row("ONE", &name, "5"));
        if name.as_str() < "2025-07-16" {
            rows.push(row("TWO", &name, "6"));
        }
    }
    rows
}

#[tokio::test]
async fn the_finished_days_of_an_answer_that_was_cut_off_are_used() {
    let server = FakeServer::start(|path| {
        if path.contains("split") {
            return success(&[]);
        }
        // The cut is in the middle of a day.
        match both_shares(path) {
            rows if rows.len() > 25 => cut_off(&rows[..25]),
            rows => success(&rows),
        }
    })
    .await;
    let source = DoltHub::for_tests(&server.address).unwrap();
    let (first, last) = (day("2025-06-01"), day("2025-08-29"));
    let both = shares(&["ONE", "TWO"]);
    let prices = source
        .daily_prices(&both, first, last, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!((prices.since, prices.trouble), (first, None));
    let days = |share: &ShareId| -> Vec<Date> {
        let pages = &prices.pages[share];
        assert_eq!(pages[0].first_day, first);
        assert_eq!(pages[pages.len() - 1].last_day, last);
        for pair in pages.windows(2) {
            assert_eq!(pair[0].last_day.tomorrow().unwrap(), pair[1].first_day);
        }
        let bars = pages.iter().flat_map(|page| &page.bars);
        bars.map(|bar| bar.day).collect()
    };
    // 65 weekdays without the holiday, each of them once and in order.
    let (one, two) = (days(&both[0]), days(&both[1]));
    assert_eq!((one.len(), two.len()), (64, 31));
    for days in [&one, &two] {
        assert!(days.windows(2).all(|two| two[0] < two[1]));
        assert!(!days.contains(&day("2025-07-04")));
    }
    assert_eq!(two[30], day("2025-07-15"));
}

#[tokio::test]
async fn days_that_a_cut_off_answer_left_out_are_noticed() {
    let server = FakeServer::start(|path| {
        if path.contains("split") {
            return success(&[]);
        }
        let mut rows = both_shares(path);
        if rows.len() <= 25 {
            return success(&rows);
        }
        // Only the longer answers are without this price.
        rows.retain(|row| !(row.contains("2025-06-10") && row.contains("TWO")));
        cut_off(&rows[..25])
    })
    .await;
    let source = DoltHub::for_tests(&server.address).unwrap();
    // The answer after the cut is a whole one.
    let (first, last) = (day("2025-06-02"), day("2025-06-20"));
    let error = source
        .daily_prices(&shares(&["ONE", "TWO"]), first, last, &BTreeMap::new())
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("an earlier answer left out"),
        "{error}"
    );
}

#[tokio::test]
async fn no_more_is_asked_when_it_takes_too_long() {
    let server = FakeServer::start(|_| success(&[])).await;
    let source = DoltHub::for_tests(&server.address).unwrap();
    let source = source.with_patience(Duration::ZERO);
    let (first, last) = (day("2024-06-03"), day("2025-06-02"));
    let error = source
        .daily_prices(&shares(&["ONE"]), first, last, &BTreeMap::new())
        .await
        .unwrap_err();
    assert_eq!(error, DoltHubError::TooSlow);
    // Only the one for splits.
    assert_eq!(server.take_requests().len(), 1);
}

#[tokio::test]
async fn older_prices_come_on_the_scale_of_the_stored_ones() {
    // Prices to 13 June are asked for now. The split in July is known, and the
    // stored prices are from after it.
    let server = FakeServer::start(|path| {
        if path.contains("split") {
            return success(&[
                r#"{"act_symbol":"ONE","ex_date":"2025-07-01","to_factor":"10","for_factor":"1"}"#
                    .into(),
            ]);
        }
        asked(
            path,
            &[
                ("ONE", "2025-06-11", "990"),
                ("ONE", "2025-06-12", "1000"),
                ("ONE", "2025-06-13", "1010"),
            ],
        )
    })
    .await;
    let source = DoltHub::for_tests(&server.address).unwrap();
    let one = shares(&["ONE"]);
    let (first, last) = (day("2025-06-09"), day("2025-06-13"));
    let mut closes = Vec::new();
    for stored in ["101", "1010"] {
        let close: rust_decimal::Decimal = stored.parse().unwrap();
        let bar = DailyBar {
            day: last,
            open: close,
            high: close,
            low: close,
            close,
            volume: 10,
        };
        let stored = BTreeMap::from([(one[0].clone(), vec![bar])]);
        let prices = source.daily_prices(&one, first, last, &stored).await;
        let prices = prices.unwrap();
        let bars = prices.pages[&one[0]].iter().flat_map(|page| &page.bars);
        closes.push(bars.map(|bar| bar.close.to_string()).collect::<Vec<_>>());
    }
    assert_eq!(closes[0], ["99", "100", "101"]);
    assert_eq!(closes[1], ["990", "1000", "1010"]);
}

#[tokio::test]
async fn a_busy_server_is_asked_again() {
    let server = FakeServer::start(|path| {
        // The first answer to each question is that it takes too long.
        static ASKED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
        if ASKED.lock().unwrap().insert(path.to_owned()) {
            return too_slow();
        }
        if path.contains("split") {
            return success(&[]);
        }
        asked(path, &[("ONE", "2025-06-02", "5")])
    })
    .await;
    let source = DoltHub::for_tests(&server.address).unwrap();
    let day = day("2025-06-02");
    let one = shares(&["ONE"]);
    let prices = source
        .daily_prices(&one, day, day, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(prices.trouble, None);
    assert_eq!(prices.pages[&one[0]][0].bars.len(), 1);
    assert_eq!(server.take_requests().len(), 4);
}

#[tokio::test]
async fn later_days_are_good_when_older_ones_do_not_come() {
    // Only the days from September to November do not come.
    let server = FakeServer::start(|path| {
        if path.contains("split") {
            return success(&[]);
        }
        if ["09", "10", "11"]
            .iter()
            .any(|month| path.contains(&format!("%272024-{month}-")))
        {
            return too_slow();
        }
        asked(
            path,
            &[("ONE", "2024-01-02", "4"), ("ONE", "2025-06-02", "5")],
        )
    })
    .await;
    let source = DoltHub::for_tests(&server.address).unwrap();
    let (first, last) = (day("2024-01-01"), day("2025-06-30"));
    let one = shares(&["ONE"]);
    let prices = source
        .daily_prices(&one, first, last, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(prices.trouble, Some(DoltHubError::TooSlow));
    // Nothing from before the gap, as days would be missing without a word.
    let pages = &prices.pages[&one[0]];
    assert!(prices.since > day("2024-11-29") && prices.since < day("2025-02-01"));
    assert_eq!(pages[0].first_day, prices.since);
    assert_eq!(pages[pages.len() - 1].last_day, last);
    for pair in pages.windows(2) {
        assert_eq!(pair[0].last_day.tomorrow().unwrap(), pair[1].first_day);
    }
    let days = pages.iter().flat_map(|page| &page.bars).map(|bar| bar.day);
    assert_eq!(days.collect::<Vec<_>>(), [day("2025-06-02")]);
    // Without the newest days there is nothing to use.
    let last = day("2024-10-15");
    let nothing = source
        .daily_prices(&one, first, last, &BTreeMap::new())
        .await;
    assert_eq!(nothing.unwrap_err(), DoltHubError::TooSlow);
}

#[tokio::test]
async fn answers_that_make_no_sense_are_refused() {
    for (answer, expected) in [
        (
            success(&[row("OTHER", "2025-06-02", "5")]),
            "a share that was not asked for",
        ),
        (
            success(&[row("ONE", "2025-06-01", "5")]),
            "a day that was not asked for",
        ),
        (
            success(&[row("ONE", "2025-06-02", "x")]),
            "a number is not one",
        ),
        (
            success(&vec![row("ONE", "2025-06-02", "5"); 1000]),
            "some can be missing",
        ),
        ((200, b"{}".to_vec()), "Data"),
        (
            (
                200,
                br#"{"query_execution_status":"Error","query_execution_message":"no such table"}"#
                    .to_vec(),
            ),
            "no such table",
        ),
        ((400, Vec::new()), "HTTP 400"),
    ] {
        let server = FakeServer::start(move |_| answer.clone()).await;
        let source = DoltHub::for_tests(&server.address).unwrap();
        let day = day("2025-06-02");
        let error = source
            .daily_prices(&shares(&["ONE"]), day, day, &BTreeMap::new())
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
        assert_ne!(error, DoltHubError::TooSlow);
    }
}
