#![allow(clippy::unwrap_used)]

#[path = "support/fake_kite.rs"]
mod fake_kite;

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

use fake_kite::FakeKite;
use jiff::{Timestamp, civil::Date};
use secrecy::{ExposeSecret, SecretString};
use stockstar_sources::kite::{Kite, KiteError, Session};

const NO_PRICES: &str = r#"{"status":"success","data":{"candles":[]}}"#;

fn session() -> Session {
    Session {
        api_key: "key1".into(),
        access_token: SecretString::from("token1".to_owned()),
        ends_at: Timestamp::MAX,
    }
}

fn day(raw: &str) -> Date {
    raw.parse().unwrap()
}

async fn prices(fake: &FakeKite, first: &str, last: &str) -> Result<usize, KiteError> {
    let kite = Kite::for_tests(&fake.address).unwrap();
    let fetches = kite
        .daily_prices(&session(), 42, day(first), day(last))
        .await?;
    Ok(fetches.len())
}

#[tokio::test]
async fn logs_in_with_a_checksum_and_never_sends_the_secret() {
    let fake = FakeKite::start(|_| {
        (
            200,
            r#"{"status":"success","data":{"user_id":"AB1","access_token":"tok"}}"#.into(),
        )
    })
    .await;
    let kite = Kite::for_tests(&fake.address).unwrap();
    let now = "2026-12-22T10:00:00Z".parse().unwrap();
    let secret = |s: &str| SecretString::from(s.to_owned());
    let session = kite
        .log_in("a", &secret("c"), &secret("b"), now)
        .await
        .unwrap();
    assert_eq!(session.access_token.expose_secret(), "tok");
    assert_eq!(session.ends_at.to_string(), "2026-12-23T00:30:00Z");

    let [request] = &fake.take_requests()[..] else {
        panic!("one request expected")
    };
    assert_eq!(
        (request.method.as_str(), request.path.as_str()),
        ("POST", "/session/token")
    );
    assert_eq!(request.headers["x-kite-version"], "3");
    let mut fields: Vec<_> = request.fields.keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(fields, ["api_key", "checksum", "request_token"]);
    // The checksum of "a" + "b" + "c".
    assert!(request.fields["checksum"].starts_with("ba7816bf8f01cfea"));
}

#[tokio::test]
async fn a_refused_login_is_explained_and_not_repeated() {
    let fake = FakeKite::start(|_| {
        (
            403,
            r#"{"status":"error","message":"no","error_type":"TokenException"}"#.into(),
        )
    })
    .await;
    let kite = Kite::for_tests(&fake.address).unwrap();
    let secret = SecretString::from("x".to_owned());
    let error = kite
        .log_in("a", &secret, &secret, Timestamp::now())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("API secret is wrong"), "{error}");
    assert_eq!(fake.take_requests().len(), 1);
}

#[tokio::test]
async fn long_ranges_are_paged_and_rate_limited() {
    let fake = FakeKite::start(|_| (200, NO_PRICES.into())).await;
    let started = Instant::now();
    assert_eq!(prices(&fake, "2015-01-01", "2025-12-31").await, Ok(5));
    // Five requests at three a second need four gaps.
    assert!(
        started.elapsed() >= Duration::from_millis(4 * 340 - 40),
        "{:?}",
        started.elapsed()
    );

    let requests = fake.take_requests();
    assert!(
        requests
            .iter()
            .all(|r| r.path == "/instruments/historical/42/day")
    );
    assert!(
        requests
            .iter()
            .all(|r| r.headers["authorization"] == "token key1:token1")
    );
    assert_eq!(requests[0].fields["from"], "2015-01-01 00:00:00");
    assert_eq!(requests[4].fields["to"], "2025-12-31 23:59:59");
    for pair in requests.windows(2) {
        let end = day(&pair[0].fields["to"][..10]);
        // Each page starts on the day after the one before it.
        assert_eq!(
            pair[1].fields["from"][..10],
            end.tomorrow().unwrap().to_string()
        );
    }
}

#[tokio::test]
async fn a_busy_kite_is_asked_again_but_not_for_ever() {
    let count = AtomicU32::new(0);
    let fake = FakeKite::start(move |_| match count.fetch_add(1, Ordering::SeqCst) {
        0 => (429, String::new()),
        1 => (503, String::new()),
        _ => (200, NO_PRICES.into()),
    })
    .await;
    assert_eq!(prices(&fake, "2025-01-01", "2025-01-02").await, Ok(1));
    assert_eq!(fake.take_requests().len(), 3);

    let fake = FakeKite::start(|_| (503, String::new())).await;
    let result = prices(&fake, "2025-01-01", "2025-01-02").await;
    assert_eq!(result, Err(KiteError::Unavailable(503)));
    assert_eq!(fake.take_requests().len(), 4);
}

#[tokio::test]
async fn refusals_are_not_repeated() {
    let ended = r#"{"status":"error","message":"old","error_type":"TokenException"}"#;
    let refused =
        r#"{"status":"error","message":"no\u001b[31m access","error_type":"PermissionException"}"#;
    let cases = [
        (403, ended, KiteError::SessionEnded),
        (
            403,
            refused,
            KiteError::Refused {
                kind: "PermissionException".into(),
                message: "no[31m access".into(),
            },
        ),
        // A redirect is not followed, so the token goes nowhere else.
        (302, "", KiteError::BadResponse("HTTP 302 Found".into())),
    ];
    for (status, body, expected) in cases {
        let fake = FakeKite::start(move |_| (status, body.into())).await;
        assert_eq!(
            prices(&fake, "2025-01-01", "2025-01-02").await,
            Err(expected)
        );
        assert_eq!(fake.take_requests().len(), 1);
    }
}

#[tokio::test]
async fn errors_never_show_the_access_token() {
    // Nothing listens on this port once the listener is gone.
    let port = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let kite = Kite::for_tests(&format!("http://{port}")).unwrap();
    let error = kite.log_out(&session()).await.unwrap_err();
    assert!(matches!(error, KiteError::Network(_)));
    assert!(!format!("{error} {error:?}").contains("token1"), "{error}");
}

#[tokio::test]
async fn other_addresses_must_use_https() {
    let kite = Kite::for_tests("http://api.kite.trade").unwrap();
    assert!(matches!(
        kite.shares(&session()).await,
        Err(KiteError::Network(_))
    ));
}
