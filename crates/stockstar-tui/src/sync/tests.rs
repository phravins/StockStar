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

use flate2::{Compression, write::GzEncoder};

use super::*;
use crate::{
    ImportArgs,
    commands::{import, prices, shares},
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
    /// The prices on BSE, which does not know the share while there are none.
    bse: Market,
    /// Days with a price on which the market was closed.
    closed: Arc<Mutex<BTreeSet<Date>>>,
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

/// A list with the company and one more share.
fn share_list() -> Vec<u8> {
    let entry = |segment: &str, isin: &str, symbol: &str| {
        format!(
            r#"{{"segment":"{segment}","isin":"{isin}","trading_symbol":"{symbol}","name":"{symbol} LTD"}}"#
        )
    };
    let list = [
        entry("NSE_EQ", "INE0SYNTH010", "EXAMPLEIND"),
        entry("NSE_EQ", "INE002A01018", "ANOTHER"),
        entry("BSE_EQ", "INE0SYNTH010", "EXAMPLEIND"),
    ];
    let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
    write!(packed, "[{}]", list.join(",")).unwrap();
    packed.finish().unwrap()
}

impl Desk {
    async fn new(prices: &[(&str, &str)]) -> Self {
        let market: Market = Arc::default();
        let status = Arc::new(AtomicU16::new(200));
        let (bse, closed) = (Market::default(), Arc::<Mutex<BTreeSet<Date>>>::default());
        let (shared, code) = (Arc::clone(&market), Arc::clone(&status));
        let (other, shut) = (Arc::clone(&bse), Arc::clone(&closed));
        let server = FakeServer::start(move |path| {
            let status = code.load(Ordering::SeqCst);
            if status != 200 {
                return (status, Vec::new());
            }
            let (nse, bse) = (shared.lock().unwrap(), other.lock().unwrap());
            let body = if path.contains("/instruments/") {
                return (200, share_list());
            } else if path.contains("NSE_INDEX") {
                let mut open = nse.clone();
                open.retain(|day, _| !shut.lock().unwrap().contains(day));
                candles(&open, path)
            } else if path.contains("NSE_EQ%7CINE0SYNTH010") {
                candles(&nse, path)
            } else if path.contains("BSE_EQ%7CINE0SYNTH010") && !bse.is_empty() {
                candles(&bse, path)
            } else {
                return (400, UNKNOWN.into());
            };
            (200, body.into())
        })
        .await;
        let mut desk = Self {
            store: Store::open_in_memory().unwrap(),
            server,
            market,
            bse,
            closed,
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
        let outcome = prices::fetch(&mut self.store, upstox, &[], false, from, now, &mut out).await;
        (outcome.unwrap(), String::from_utf8(out).unwrap())
    }

    /// The day ranges that were asked for on NSE since the last call.
    fn asked(&self) -> Vec<String> {
        let requests = self.server.take_requests();
        let shares = requests.iter().filter(|path| path.contains("NSE_EQ%7C"));
        shares.map(|path| range(path).join(" to ")).collect()
    }

    fn history(&self) -> PriceHistory {
        let isin = "INE0SYNTH010".parse().unwrap();
        self.store.price_history(&isin).unwrap().unwrap()
    }

    fn rescaled_on(&self) -> Option<String> {
        self.history().rescaled_on.map(|day| day.to_string())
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
    let expected = "EXAMPLEIND: 3 days stored, the last is 2025-06-04; up to date to 2025-06-04, \
                    0 compared with BSE\n";
    assert_eq!(text, expected);
    assert!(desk.asked().is_empty());

    // Two days later, only a month before the last stored day is asked for.
    desk.trade(&[("2025-06-05", "98"), ("2025-06-06", "97")]);
    desk.fetch("2025-06-07T06:00:00Z", None).await;
    assert_eq!(desk.asked(), ["2025-06-01 to 2025-06-06"]);
    assert_eq!(desk.stored().len(), 5);

    // After the weekend one request finds no new prices, and is not repeated.
    desk.fetch("2025-06-09T06:00:00Z", None).await;
    assert_eq!(desk.asked(), ["2025-06-01 to 2025-06-08"]);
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
    assert_eq!(desk.asked(), ["2025-05-28 to 2025-06-04"]);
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
    assert_eq!(desk.asked(), ["2025-06-01 to 2025-06-05"]);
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
        text.contains("EXAMPLEBNK: Upstox knows no share with this ISIN"),
        "{text}"
    );
    assert!(
        text.contains("EXAMPLEIND: 3 days stored, the last is 2025-06-04"),
        "{text}"
    );
}

/// The same closing price on so many days in a row.
fn steady(first: &str, count: i32, close: &str) -> Vec<(Date, String)> {
    let days = day(first).series(1.day()).take(count as usize);
    days.map(|day| (day, close.to_owned())).collect()
}

#[tokio::test]
async fn only_the_ends_of_a_long_history_are_asked_for() {
    let mut desk = Desk::new(&[]).await;
    let days = steady("2025-01-01", 155, "100");
    desk.market.lock().unwrap().extend(days);
    desk.fetch(THURSDAY, Some("2025-01-01")).await;
    desk.trade(&[("2024-12-31", "100"), ("2025-06-05", "100")]);
    desk.asked();
    let (_, text) = desk.fetch(FRIDAY, Some("2024-12-30")).await;
    assert_eq!(
        desk.asked(),
        ["2024-12-30 to 2025-01-31", "2025-05-05 to 2025-06-05"]
    );
    assert_eq!(desk.history().days, 157, "{text}");
}

#[tokio::test]
async fn a_price_from_a_day_without_trading_is_held_back() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.closed.lock().unwrap().insert(day("2025-06-03"));
    let (outcome, text) = desk.fetch(THURSDAY, Some("2025-06-01")).await;
    assert_eq!(outcome, Outcome::Good);
    assert!(
        text.contains("1 day held back, from 2025-06-03: NSE was closed"),
        "{text}"
    );
    assert_eq!(desk.stored(), ["2025-06-02 100", "2025-06-04 99.05"]);
}

/// The calendar can come later than the prices of the last day.
#[tokio::test]
async fn the_last_day_does_not_wait_for_the_calendar() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.closed.lock().unwrap().insert(day("2025-06-04"));
    desk.fetch(THURSDAY, Some("2025-06-01")).await;
    assert_eq!(desk.stored().len(), 3);
}

/// Prices that are doubled on NSE for some weeks, as for a real share in 2022.
#[tokio::test]
async fn prices_on_a_wrong_scale_are_held_back_until_they_are_right() {
    let mut desk = Desk::new(&[]).await;
    let right = steady("2025-05-20", 16, "50");
    let mut wrong = right.clone();
    for (_, close) in &mut wrong[4..14] {
        "100".clone_into(close);
    }
    desk.bse.lock().unwrap().extend(right.clone());
    desk.market.lock().unwrap().extend(wrong);
    let (outcome, text) = desk.fetch(THURSDAY, Some("2025-05-20")).await;
    assert_eq!(outcome, Outcome::Good);
    assert!(
        text.contains(
            "10 days held back, from 2025-05-24: the close of 100 is on a wrong scale: it was 50 on BSE"
        ),
        "{text}"
    );
    let history = desk.history();
    assert_eq!((history.days, history.compared_days), (6, 6));
    assert_eq!((history.held.len(), history.missing_days), (10, 0));

    // Upstox corrects them, and the next run judges every day again.
    desk.market.lock().unwrap().extend(right);
    desk.trade(&[("2025-06-05", "50")]);
    desk.bse
        .lock()
        .unwrap()
        .insert(day("2025-06-05"), "50".into());
    desk.asked();
    desk.fetch(FRIDAY, None).await;
    assert_eq!(desk.asked(), ["2025-05-20 to 2025-06-05"]);
    let history = desk.history();
    assert_eq!((history.days, history.compared_days), (17, 17));
    assert_eq!(history.held, []);
}

/// As for many companies that were listed from 2020 on.
#[tokio::test]
async fn prices_from_before_the_listing_are_held_back() {
    let mut desk = Desk::new(&[("2025-03-03", "66"), ("2025-03-04", "65")]).await;
    desk.trade(&THREE_DAYS);
    let listed = steady("2025-06-02", 3, "100");
    desk.bse.lock().unwrap().extend(listed);
    let (_, text) = desk.fetch(THURSDAY, Some("2025-03-01")).await;
    assert!(
        text.contains(
            "2 days held back, from 2025-03-03: the close of 66 is from before 2025-06-02"
        ),
        "{text}"
    );
    assert_eq!(desk.history().days, 3);
}

/// As in 2021 for a real share that trades on NSE only.
#[tokio::test]
async fn a_jump_that_is_taken_back_is_held_back() {
    let mut desk = Desk::new(&[]).await;
    let mut wrong = steady("2025-05-20", 16, "10");
    for (_, close) in &mut wrong[4..] {
        "50".clone_into(close);
    }
    desk.market.lock().unwrap().extend(wrong);
    let (_, text) = desk.fetch(THURSDAY, Some("2025-05-20")).await;
    assert!(!text.contains("held back"), "{text}");
    let jump = "jump from 10 on 2025-05-23 to 50 on 2025-05-24, as in a demerger";
    assert!(text.contains(jump), "{text}");
    let mut shown = Vec::new();
    prices::show(
        &desk.store,
        "EXAMPLEIND",
        5,
        THURSDAY.parse().unwrap(),
        &mut shown,
    )
    .unwrap();
    assert!(String::from_utf8(shown).unwrap().contains(jump));
    // Nothing is stored any more that says when the price jumped, so the next
    // run asks for the whole history.
    desk.trade(&[("2025-06-05", "10")]);
    desk.asked();
    let (_, text) = desk.fetch(FRIDAY, None).await;
    assert_eq!(desk.asked().last().unwrap(), "2025-05-20 to 2025-06-05");
    assert!(
        text.contains(
            "12 days held back, from 2025-05-24: the close of 50 is on a wrong scale: all \
             prices from 2025-05-24 to 2025-06-04 are about 5 times too high"
        ),
        "{text}"
    );
    assert_eq!(desk.history().days, 5);
}

#[tokio::test]
async fn a_price_far_from_bse_is_kept_and_named() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.bse.lock().unwrap().extend([
        (day("2025-06-02"), "100".to_owned()),
        (day("2025-06-04"), "120".to_owned()),
    ]);
    let (_, text) = desk.fetch(THURSDAY, Some("2025-06-01")).await;
    assert!(
        text.contains("1 day far from the price on BSE, from 2025-06-04: 99.05 here and 120 there"),
        "{text}"
    );
    let history = desk.history();
    assert_eq!((history.days, history.compared_days), (3, 2));
    assert_eq!(history.disputed.len(), 1);
}

#[tokio::test]
async fn any_share_on_the_list_can_be_searched_and_fetched() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    let upstox = || Upstox::for_tests(&desk.server.address, Duration::from_millis(1)).unwrap();
    let (first, second, third) = (upstox(), upstox(), upstox());
    let now = THURSDAY.parse().unwrap();
    let mut out = Vec::new();
    let found = shares::search(&mut desk.store, &first, "another", now, &mut out).await;
    assert_eq!(found.unwrap(), Outcome::Good);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("ANOTHER       INE002A01018  NSE "), "{text}");

    // The share without prices is named, and the others are still fetched.
    let from = Some(day("2025-06-01"));
    let mut out = Vec::new();
    let all = prices::fetch(&mut desk.store, second, &[], true, from, now, &mut out).await;
    assert_eq!(all.unwrap(), Outcome::Problems);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("ANOTHER: Upstox knows no share"), "{text}");
    assert!(
        text.contains("1 shares brought up to date, 1 not"),
        "{text}"
    );
    assert_eq!(desk.stored().len(), 3);

    let (names, mut out) = (["ANOTHE".to_owned()], Vec::new());
    let unknown = prices::fetch(&mut desk.store, third, &names, false, None, now, &mut out);
    let error = unknown.await.unwrap_err().to_string();
    assert!(
        error.contains("did you mean ANOTHER (ANOTHER LTD)?"),
        "{error}"
    );
}
