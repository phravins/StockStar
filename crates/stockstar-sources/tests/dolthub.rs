#![allow(clippy::unwrap_used)]

use jiff::civil::Date;
use stockstar_core::{ShareId, SourceKind};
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
    let prices = source.daily_prices(&wanted, first, last).await.unwrap();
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

#[tokio::test]
async fn a_question_that_takes_too_long_is_cut() {
    let server = FakeServer::start(|path| {
        if path.contains("split") {
            return success(&[]);
        }
        if path.matches("%272025-").count() > 10 {
            // Some rows come, but not all of them.
            let text = r#"{"query_execution_status":"Error","query_execution_message":"query error: context deadline exceeded","rows":[]}"#;
            return (200, text.into());
        }
        asked(path, &[("ONE", "2025-06-02", "5"), ("ONE", "2025-07-01", "6")])
    })
    .await;
    let source = DoltHub::for_tests(&server.address).unwrap();
    let (first, last) = (day("2025-06-01"), day("2025-07-01"));
    let one = shares(&["ONE"]);
    let prices = source.daily_prices(&one, first, last).await.unwrap();
    let pages = &prices[&one[0]];
    assert_eq!(pages.len(), 4);
    let days: Vec<Date> = pages
        .iter()
        .flat_map(|page| &page.bars)
        .map(|bar| bar.day)
        .collect();
    assert_eq!(days, [day("2025-06-02"), day("2025-07-01")]);
    for pair in pages.windows(2) {
        assert_eq!(pair[0].last_day.tomorrow().unwrap(), pair[1].first_day);
    }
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
            .daily_prices(&shares(&["ONE"]), day, day)
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
        assert_ne!(error, DoltHubError::TooSlow);
    }
}
