use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU16, Ordering},
    },
    time::Duration,
};

use super::*;
use crate::{
    ImportArgs,
    commands::{import, prices},
    fake_server::FakeServer,
};

const COMPANY: &str =
    include_str!("../../../stockstar-sources/tests/fixtures/ind_as_consolidated_q4.xml");
const BANK: &str = include_str!("../../../stockstar-sources/tests/fixtures/bank_standalone_q1.xml");
const UNKNOWN: &str = r#"{"errors":[{"errorCode":"UDAPI100011","message":"Invalid"}]}"#;

/// The closing prices that the stand-in for Upstox knows for the company.
type Market = Arc<Mutex<BTreeMap<Date, String>>>;

/// A store with one company, and a stand-in for Upstox.
struct Desk {
    store: Store,
    server: FakeServer,
    market: Market,
    /// The HTTP status of the answers.
    status: Arc<AtomicU16>,
}

fn day(raw: &str) -> Date {
    raw.parse().unwrap()
}

/// The first and last day in the path of a request, which has the last first.
fn range(path: &str) -> [&str; 2] {
    let mut parts = path.rsplit('/');
    [parts.next().unwrap(), parts.next().unwrap()]
}

fn candles(market: &BTreeMap<Date, String>, path: &str) -> String {
    let [first, last] = range(path).map(day);
    let rows = market.range(first..=last).rev().map(|(day, close)| {
        format!(r#"["{day}T00:00:00+05:30",{close},{close},{close},{close},9,0]"#)
    });
    format!(
        r#"{{"data":{{"candles":[{}]}}}}"#,
        rows.collect::<Vec<_>>().join(",")
    )
}

impl Desk {
    async fn new(prices: &[(&str, &str)]) -> Self {
        let market: Market = Arc::default();
        let status = Arc::new(AtomicU16::new(200));
        let (shared, code) = (Arc::clone(&market), Arc::clone(&status));
        let server = FakeServer::start(move |path| match code.load(Ordering::SeqCst) {
            200 if path.contains("INE0SYNTH010") => (200, candles(&shared.lock().unwrap(), path)),
            200 => (400, UNKNOWN.to_owned()),
            code => (code, String::new()),
        })
        .await;
        let mut desk = Self {
            store: Store::open_in_memory().unwrap(),
            server,
            market,
            status,
        };
        desk.import("INDAS_1_25042025183000_WEB.xml", COMPANY, None);
        desk.trade(prices);
        desk
    }

    fn import(&mut self, name: &str, text: &str, isin: Option<&str>) {
        let dir = tempfile::tempdir().unwrap();
        let path: PathBuf = dir.path().join(name);
        fs::write(&path, text).unwrap();
        let args = ImportArgs {
            files: vec![path],
            isin: isin.map(|isin| isin.parse().unwrap()),
            filed: None,
            form: None,
            replace: false,
        };
        let outcome = import::run(&mut self.store, args, &mut Vec::new()).unwrap();
        assert_eq!(outcome, Outcome::Good);
    }

    fn trade(&self, prices: &[(&str, &str)]) {
        let prices = prices
            .iter()
            .map(|(date, close)| (day(date), (*close).to_owned()));
        self.market.lock().unwrap().extend(prices);
    }

    /// Runs `fetch` for every company at the given time.
    async fn fetch(&mut self, now: &str, from: Option<&str>) -> (Outcome, String) {
        let upstox = Upstox::for_tests(&self.server.address, Duration::from_millis(1)).unwrap();
        let (now, from) = (now.parse().unwrap(), from.map(day));
        let mut out = Vec::new();
        let outcome = prices::fetch(&mut self.store, upstox, &[], from, now, &mut out).await;
        (outcome.unwrap(), String::from_utf8(out).unwrap())
    }

    /// The day ranges that were asked for since the last call.
    fn asked(&self) -> Vec<String> {
        self.server
            .take_requests()
            .iter()
            .map(|path| range(path).join(" to "))
            .collect()
    }

    fn rescaled_on(&self) -> Option<String> {
        let isin = "INE0SYNTH010".parse().unwrap();
        let history = self.store.price_history(&isin).unwrap().unwrap();
        history.rescaled_on.map(|day| day.to_string())
    }

    fn stored(&self) -> Vec<String> {
        let isin = "INE0SYNTH010".parse().unwrap();
        let bars = self.store.latest_prices(&isin, 100).unwrap();
        bars.iter()
            .map(|b| format!("{} {}", b.bar.day, b.bar.close))
            .collect()
    }
}

// Monday to Wednesday.
const THREE_DAYS: [(&str, &str); 3] = [
    ("2025-06-02", "100"),
    ("2025-06-03", "101.5"),
    ("2025-06-04", "99.05"),
];
/// 11:30 in India, when Wednesday is complete.
const THURSDAY: &str = "2025-06-05T06:00:00Z";
const FRIDAY: &str = "2025-06-06T06:00:00Z";

#[test]
fn a_day_is_complete_after_midnight_in_india() {
    let last = |now: &str| last_complete_day(now.parse().unwrap()).to_string();
    assert_eq!(last("2025-06-04T18:29:00Z"), "2025-06-03"); // 23:59 in India
    assert_eq!(last("2025-06-04T18:30:00Z"), "2025-06-04"); // midnight, a new day
}

#[tokio::test]
async fn a_second_run_fetches_only_missing_days() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    let (outcome, text) = desk.fetch(THURSDAY, Some("2025-06-01")).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    assert_eq!(desk.asked(), ["2025-06-01 to 2025-06-04"]);
    assert_eq!(
        desk.stored(),
        ["2025-06-02 100", "2025-06-03 101.5", "2025-06-04 99.05"]
    );

    // On the same day nothing is missing, so nothing is sent.
    let (outcome, text) = desk.fetch(THURSDAY, None).await;
    assert_eq!(outcome, Outcome::Good);
    let expected = "EXAMPLEIND: 3 days stored, the last is 2025-06-04; up to date to 2025-06-04\n";
    assert_eq!(text, expected);
    assert!(desk.asked().is_empty());

    // Two days later, only the days since the last stored one are asked for.
    desk.trade(&[("2025-06-05", "98"), ("2025-06-06", "97")]);
    desk.fetch("2025-06-07T06:00:00Z", None).await;
    assert_eq!(desk.asked(), ["2025-06-04 to 2025-06-06"]);
    assert_eq!(desk.stored().len(), 5);

    // After the weekend one request finds no new prices, and is not repeated.
    desk.fetch("2025-06-09T06:00:00Z", None).await;
    assert_eq!(desk.asked(), ["2025-06-06 to 2025-06-08"]);
    desk.fetch("2025-06-09T07:00:00Z", None).await;
    assert!(desk.asked().is_empty());
}

#[tokio::test]
async fn a_day_that_arrives_late_is_picked_up() {
    let mut desk = Desk::new(&THREE_DAYS[..2]).await;
    let (_, text) = desk.fetch(THURSDAY, Some("2025-06-01")).await;
    assert!(
        text.contains("the last is 2025-06-03; up to date to 2025-06-04"),
        "{text}"
    );
    desk.trade(&[THREE_DAYS[2], ("2025-06-05", "98")]);
    desk.fetch(FRIDAY, None).await;
    assert_eq!(desk.stored().len(), 4);
}

#[tokio::test]
async fn the_first_fetch_goes_ten_years_back() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.fetch(THURSDAY, None).await;
    assert_eq!(desk.asked(), ["2015-06-05 to 2025-06-04"]);
}

#[tokio::test]
async fn earlier_days_can_be_added() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.trade(&[("2025-05-30", "96")]);
    desk.fetch(THURSDAY, Some("2025-06-01")).await;
    desk.asked();
    desk.fetch(THURSDAY, Some("2025-05-28")).await;
    assert_eq!(desk.asked(), ["2025-05-28 to 2025-06-02"]);
    assert_eq!(desk.stored().len(), 4);
    // A later start than the stored one asks for nothing.
    desk.fetch(THURSDAY, Some("2025-06-03")).await;
    assert!(desk.asked().is_empty());
}

#[tokio::test]
async fn changed_history_is_fetched_again_in_full() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.fetch(THURSDAY, Some("2025-06-01")).await;
    desk.asked();
    // A split halves every past price at the source.
    desk.trade(&[
        ("2025-06-02", "50"),
        ("2025-06-03", "50.75"),
        ("2025-06-04", "49.525"),
        ("2025-06-05", "51"),
    ]);
    let (outcome, text) = desk.fetch(FRIDAY, None).await;
    assert_eq!(outcome, Outcome::Good);
    assert!(text.contains("past prices have changed"), "{text}");
    assert_eq!(
        desk.asked(),
        ["2025-06-04 to 2025-06-05", "2025-06-01 to 2025-06-05"]
    );
    let expected = [
        "2025-06-02 50",
        "2025-06-03 50.75",
        "2025-06-04 49.525",
        "2025-06-05 51",
    ];
    assert_eq!(desk.stored(), expected);
    assert_eq!(desk.rescaled_on().as_deref(), Some("2025-06-05"));
}

#[tokio::test]
async fn a_corrected_price_is_not_a_new_scale() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.fetch(THURSDAY, Some("2025-06-01")).await;
    desk.trade(&[("2025-06-04", "99.10"), ("2025-06-05", "98")]);
    let (_, text) = desk.fetch(FRIDAY, None).await;
    assert!(text.contains("past prices have changed"), "{text}");
    assert_eq!(desk.stored()[2], "2025-06-04 99.1");
    assert_eq!(desk.rescaled_on(), None);
}

#[tokio::test]
async fn a_shorter_history_does_not_replace_a_longer_one() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.fetch(THURSDAY, Some("2025-06-01")).await;
    let before = desk.stored();
    *desk.market.lock().unwrap() = BTreeMap::from([(day("2025-06-05"), "51".to_owned())]);
    let (outcome, text) = desk.fetch(FRIDAY, None).await;
    assert_eq!(outcome, Outcome::Problems);
    assert!(text.contains("now start on 2025-06-05"), "{text}");
    assert_eq!(desk.stored(), before);
}

#[tokio::test]
async fn an_empty_answer_is_not_remembered() {
    let mut desk = Desk::new(&[]).await;
    let (outcome, text) = desk.fetch(THURSDAY, Some("2025-06-01")).await;
    assert_eq!(outcome, Outcome::Problems);
    assert!(text.contains("nothing was changed"), "{text}");
    desk.trade(&THREE_DAYS);
    desk.fetch(THURSDAY, Some("2025-06-01")).await;
    assert_eq!(desk.stored().len(), 3);

    // Nor does it wipe what is stored.
    desk.market.lock().unwrap().clear();
    let (outcome, _) = desk.fetch(FRIDAY, None).await;
    assert_eq!((outcome, desk.stored().len()), (Outcome::Problems, 3));
}

#[tokio::test]
async fn a_failure_changes_nothing() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.fetch(THURSDAY, Some("2025-06-01")).await;
    let before = desk.stored();
    desk.status.store(503, Ordering::SeqCst);
    let (outcome, text) = desk.fetch(FRIDAY, None).await;
    assert_eq!(outcome, Outcome::Problems);
    assert!(text.contains("not available now"), "{text}");
    assert_eq!(desk.stored(), before);
}

#[tokio::test]
async fn one_unknown_company_does_not_stop_the_others() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.import(
        "BANKING_1_25072025183000_WEB.xml",
        BANK,
        Some("INE0TESTB012"),
    );
    let (outcome, text) = desk.fetch(THURSDAY, Some("2025-06-01")).await;
    assert_eq!(outcome, Outcome::Problems);
    assert!(
        text.contains("EXAMPLEBNK: Upstox knows no NSE share with this ISIN"),
        "{text}"
    );
    assert!(
        text.contains("EXAMPLEIND: 3 days stored, the last is 2025-06-04"),
        "{text}"
    );
}
