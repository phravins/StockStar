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
use stockstar_core::{Basis, Metric};
use stockstar_sources::{ecb::Ecb, fincrux::Fincrux, key::Key, sec::Sec};

mod services;

use super::*;
use crate::{
    ImportArgs,
    commands::{
        import,
        prices::{self, Sources},
        rate, results, shares, show,
    },
    fake_server::FakeServer,
};

const COMPANY: &str =
    include_str!("../../../stockstar-sources/tests/fixtures/ind_as_consolidated_q4.xml");
const BANK: &str = include_str!("../../../stockstar-sources/tests/fixtures/bank_standalone_q1.xml");
const UNKNOWN: &str = r#"{"errors":[{"errorCode":"UDAPI100011","message":"Invalid"}]}"#;

/// The closing prices that the stand-in for Upstox knows for the company.
type Closes = Arc<Mutex<BTreeMap<Date, String>>>;
/// What the services answer that need a key.
type Services = Arc<Mutex<Option<Box<dyn FnMut(&str) -> (u16, String) + Send>>>>;

/// A store with one company, and a stand-in for all sources.
struct Desk {
    store: Store,
    server: FakeServer,
    market: Closes,
    /// The prices on BSE, which does not know the share while there are none.
    bse: Closes,
    /// The prices of a share in the United States.
    us: Closes,
    /// The source for the United States gives up on questions about days
    /// before this one.
    busy_before: Arc<Mutex<Option<Date>>>,
    /// Days with a price on which the market was closed.
    closed: Arc<Mutex<BTreeSet<Date>>>,
    /// The results of Apple at the SEC.
    sec: Arc<Mutex<String>>,
    /// The HTTP status of the answers.
    status: Arc<AtomicU16>,
    services: Services,
    /// Whether the user has keys for them.
    has_keys: bool,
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

/// The answer of DoltHub, which has the days in the question.
fn rows(market: &BTreeMap<Date, String>, path: &str) -> String {
    let asked = market
        .iter()
        .filter(|(day, _)| path.contains(&day.to_string()));
    let rows = asked.map(|(day, close)| {
        format!(
            r#"{{"date":"{day}","act_symbol":"EXMPL","open":"{close}","high":"{close}","low":"{close}","close":"{close}","volume":"9"}}"#
        )
    });
    answer(&rows.collect::<Vec<_>>().join(","))
}

const TOO_SLOW: &str = r#"{"query_execution_status":"Error",
    "query_execution_message":"query error: context deadline exceeded","rows":[]}"#;

/// Whether a question to DoltHub has a day before this one.
fn gives_up(path: &str, busy_before: Option<Date>) -> bool {
    let days = path
        .split("%27")
        .filter_map(|part| part.parse::<Date>().ok());
    busy_before.is_some_and(|busy| days.into_iter().any(|day| day < busy))
}

fn answer(rows: &str) -> String {
    format!(
        r#"{{"query_execution_status":"Success","query_execution_message":"","rows":[{rows}]}}"#
    )
}

const US_LIST: &str = r#"[
    {"segment":"US_EQ","trading_symbol":"EXMPL","name":"Example Inc.","foreign_exchange":"NASDAQ"},
    {"segment":"US_EQ","trading_symbol":"AAPL","name":"Apple Inc.","foreign_exchange":"NASDAQ"},
    {"segment":"US_EQ","trading_symbol":"ANOTHER","name":"Another Inc.","foreign_exchange":"NYSE"}
]"#;

const RATES: &str = r#"<Envelope xmlns="http://www.gesmes.org/xml/2002-08-01"><Cube>
    <Cube time="2025-06-04"><Cube currency="USD" rate="1.25"/></Cube></Cube></Envelope>"#;

/// Results of Apple with made-up amounts.
const SEC_RESULTS: &str =
    include_str!("../../../stockstar-sources/tests/fixtures/sec_company_facts.json");

/// Shares in India: one on both exchanges, one only on NSE and one only on BSE.
/// The company of the store has no real ISIN and so is left out.
fn share_list() -> Vec<u8> {
    let entry = |segment: &str, isin: &str, symbol: &str, code: &str| {
        format!(
            r#"{{"segment":"{segment}","isin":"{isin}","trading_symbol":"{symbol}","name":"{symbol} LTD","exchange_token":"{code}"}}"#
        )
    };
    let list = [
        entry("NSE_EQ", "INE0SYNTH010", "EXAMPLEIND", "77"),
        entry("NSE_EQ", "INE002A01018", "ANOTHER", "78"),
        entry("NSE_EQ", "INE789C01016", "BOTH", "79"),
        entry("BSE_EQ", "INE789C01016", "BOTH", "500123"),
        entry("BSE_EQ", "INE123A01012", "ONLYBSE", "512345"),
    ];
    pack(&format!("[{}]", list.join(",")))
}

fn pack(text: &str) -> Vec<u8> {
    let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
    packed.write_all(text.as_bytes()).unwrap();
    packed.finish().unwrap()
}

impl Desk {
    async fn new(prices: &[(&str, &str)]) -> Self {
        let market = Closes::default();
        let us = Closes::default();
        let status = Arc::new(AtomicU16::new(200));
        let (bse, closed) = (Closes::default(), Arc::<Mutex<BTreeSet<Date>>>::default());
        let (shared, code) = (Arc::clone(&market), Arc::clone(&status));
        let (other, shut) = (Arc::clone(&bse), Arc::clone(&closed));
        let abroad = Arc::clone(&us);
        let busy_before = Arc::<Mutex<Option<Date>>>::default();
        let busy = Arc::clone(&busy_before);
        let sec = Arc::new(Mutex::new(SEC_RESULTS.to_owned()));
        let results = Arc::clone(&sec);
        let services = Services::default();
        let with_key = Arc::clone(&services);
        let server = FakeServer::start(move |path| {
            if path.starts_with("/time_series") || path.starts_with("/api/financials/") {
                let mut answer = with_key.lock().unwrap();
                let (status, text) = answer.as_mut().unwrap()(path);
                return (status, text.into());
            }
            let status = code.load(Ordering::SeqCst);
            if status != 200 {
                return (status, Vec::new());
            }
            let (nse, bse) = (shared.lock().unwrap(), other.lock().unwrap());
            let body = if path.contains("/instruments/exchange/US") {
                return (200, pack(US_LIST));
            } else if path.contains("FROM+split") {
                answer("")
            } else if path.contains("FROM+ohlcv") && gives_up(path, *busy.lock().unwrap()) {
                TOO_SLOW.into()
            } else if path.contains("FROM+ohlcv") {
                rows(&abroad.lock().unwrap(), path)
            } else if path == "/submissions/CIK0000320193.json" {
                r#"{"name":"Apple Inc.","sic":"3571","tickers":["AAPL"],"filings":{"recent":{
                    "form":["10-Q"],"filingDate":["2026-01-30"],"reportDate":["2025-12-27"]}}}"#
                    .into()
            } else if path == "/api/xbrl/companyfacts/CIK0000320193.json" {
                results.lock().unwrap().clone()
            } else if path.contains("eurofxref") {
                RATES.into()
            } else if path.contains("BSE_EQ%7CINE123A01012")
                || path.contains("BSE_EQ%7CINE789C01016")
            {
                candles(&bse, path)
            } else if path.contains("NSE_EQ%7CINE789C01016") {
                candles(&nse, path)
            } else if path.contains("/instruments/") {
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
            us,
            busy_before,
            closed,
            sec,
            status,
            services,
            has_keys: false,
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

    fn sources(&self) -> Sources {
        let address = &self.server.address;
        let key = |text| self.has_keys.then(|| Key::new(text).unwrap());
        let minute = Duration::from_millis(20);
        Sources {
            upstox: Upstox::for_tests(address, Duration::from_millis(1)).unwrap(),
            twelvedata: key("made-up-fast")
                .map(|key| TwelveData::for_tests(address, key, minute).unwrap()),
            fincrux: key("made-up-slow").map(|key| Fincrux::for_tests(address, key).unwrap()),
            dolthub: DoltHub::for_tests(address).unwrap(),
            sec: Sec::for_tests(address).unwrap(),
            ecb: Ecb::for_tests(address).unwrap(),
        }
    }

    /// Runs `fetch` for every company at the given time.
    async fn fetch(&mut self, now: &str, from: Option<&str>) -> (Outcome, String) {
        self.fetch_these(&[], now, from).await
    }

    async fn fetch_these(
        &mut self,
        names: &[&str],
        now: &str,
        from: Option<&str>,
    ) -> (Outcome, String) {
        let (now, from) = (now.parse().unwrap(), from.map(day));
        let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        let sources = self.sources();
        let mut out = Vec::new();
        let outcome =
            prices::fetch(&mut self.store, sources, &names, false, from, now, &mut out).await;
        (outcome.unwrap(), String::from_utf8(out).unwrap())
    }

    /// What a command writes.
    fn shown(&self, command: impl FnOnce(&Store, &mut Vec<u8>) -> Result<Outcome>) -> String {
        let mut out = Vec::new();
        command(&self.store, &mut out).unwrap();
        String::from_utf8(out).unwrap()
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
    let last = |now: &str| last_complete_day(Market::India, now.parse().unwrap()).to_string();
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
        text.contains("1 day held back, from 2025-06-03: the exchanges were closed"),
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
    let (first, second, third) = (desk.sources().upstox, desk.sources(), desk.sources());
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
        text.contains("2 shares brought up to date, 2 not"),
        "{text}"
    );
    assert_eq!(desk.stored().len(), 3);

    let (names, mut out) = (["ANOTHE".to_owned()], Vec::new());
    let unknown = prices::fetch(&mut desk.store, third, &names, false, None, now, &mut out);
    let error = unknown.await.unwrap_err().to_string();
    assert!(
        error.contains("did you mean ANOTHER (ANOTHER LTD), US:ANOTHER (Another Inc.)?"),
        "{error}"
    );
}

/// The days with a close, as stored for any share.
fn stored(desk: &Desk, share: &str) -> Vec<String> {
    let bars = desk.store.latest_prices(&share.parse().unwrap(), 100);
    let bars = bars.unwrap().into_iter();
    bars.map(|b| format!("{} {} {}", b.bar.day, b.bar.close, b.source))
        .collect()
}

#[tokio::test]
async fn a_share_only_on_bse_has_the_prices_of_bse() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.bse.lock().unwrap().extend([
        (day("2025-06-02"), "10".to_owned()),
        (day("2025-06-04"), "11".to_owned()),
    ]);
    // Its number on BSE is enough.
    let from = Some("2025-06-01");
    let (outcome, text) = desk.fetch_these(&["512345"], THURSDAY, from).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    assert_eq!(
        text,
        "ONLYBSE: 2 days stored, the last is 2025-06-04; up to date to 2025-06-04, only on BSE\n"
    );
    assert_eq!(
        stored(&desk, "INE123A01012"),
        ["2025-06-02 10 Upstox, BSE", "2025-06-04 11 Upstox, BSE"]
    );
    let now = THURSDAY.parse().unwrap();
    let text = desk.shown(|store, out| prices::show(store, "ONLYBSE", 5, now, out));
    let expected =
        "Prices of BSE, the only exchange with this share; the market was open on 1 more";
    assert!(text.contains(expected), "{text}");
    assert!(!text.contains("Close on BSE"), "{text}");
    let text = desk.shown(|store, out| results::needed(store, "ONLYBSE", false, now, out));
    assert!(
        text.contains("https://www.bseindia.com\n       look up 512345"),
        "{text}"
    );
}

/// Companies that begin on BSE often come to NSE later.
#[tokio::test]
async fn prices_of_nse_replace_those_of_bse_when_a_share_comes_there() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.bse
        .lock()
        .unwrap()
        .extend([(day("2025-05-30"), "95".to_owned())]);
    desk.bse
        .lock()
        .unwrap()
        .extend(steady("2025-06-02", 3, "100"));
    desk.fetch_these(&["BOTH"], THURSDAY, Some("2025-05-28"))
        .await;
    // As if it had been fetched when it was only on BSE.
    let share: ShareId = "INE789C01016".parse().unwrap();
    let upstox = desk.sources().upstox;
    let isin = share.isin().unwrap();
    let (first, last) = (day("2025-05-28"), day("2025-06-04"));
    let fetches = upstox
        .daily_prices(Exchange::Bse, &isin, first, last)
        .await
        .unwrap();
    let update = PriceUpdate {
        asked_from: first,
        asked_to: last,
        wanted_from: None,
        fetches,
        replace: true,
        rescaled_on: None,
        other_closes: BTreeMap::new(),
        disputed: Vec::new(),
    };
    desk.store.save_prices(&share, &update).unwrap();
    assert_eq!(stored(&desk, "INE789C01016").len(), 4);
    desk.trade(&[("2025-06-05", "98")]);
    let (outcome, text) = desk.fetch_these(&["BOTH"], FRIDAY, None).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    assert_eq!(
        stored(&desk, "INE789C01016"),
        [
            "2025-06-02 100 Upstox",
            "2025-06-03 101.5 Upstox",
            "2025-06-04 99.05 Upstox",
            "2025-06-05 98 Upstox"
        ]
    );
}

#[tokio::test]
async fn the_close_on_bse_stands_beside_the_one_on_nse() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.bse
        .lock()
        .unwrap()
        .extend([(day("2025-06-02"), "100.25".to_owned())]);
    desk.fetch(THURSDAY, Some("2025-06-01")).await;
    let now = THURSDAY.parse().unwrap();
    let text = desk.shown(|store, out| prices::show(store, "EXAMPLEIND", 5, now, out));
    let lines: Vec<Vec<&str>> = text
        .lines()
        .map(|l| l.split_whitespace().collect())
        .collect();
    assert!(text.contains("Close on BSE"), "{text}");
    let of = |day: &str| {
        lines
            .iter()
            .find(|line| line.first() == Some(&day))
            .unwrap()
    };
    assert_eq!(of("2025-06-02")[4..6], ["100.00", "100.25"]);
    assert_eq!(of("2025-06-03")[4..6], ["101.50", "-"]);
}

#[test]
fn a_day_is_complete_after_midnight_in_new_york() {
    let last = |now: &str| last_complete_day(Market::UnitedStates, now.parse().unwrap());
    assert_eq!(last("2025-06-05T04:59:00Z"), day("2025-06-03"));
    assert_eq!(last("2025-06-05T05:00:00Z"), day("2025-06-04"));
    // On Monday the last trading day is Friday.
    assert_eq!(last("2025-06-09T12:00:00Z"), day("2025-06-06"));
}

#[tokio::test]
async fn a_share_in_the_united_states_has_prices_and_results() {
    let mut desk = Desk::new(&[]).await;
    desk.us
        .lock()
        .unwrap()
        .extend(THREE_DAYS.map(|(date, close)| (day(date), close.to_owned())));
    let from = Some("2025-06-01");
    let (outcome, text) = desk.fetch_these(&["exmpl", "AAPL"], THURSDAY, from).await;
    assert_eq!(outcome, Outcome::Problems);
    assert!(
        text.contains("EXMPL: no results: the number of this company"),
        "{text}"
    );
    assert!(
        text.contains(
            "AAPL: 2 filings from the SEC, 2 new, the latest to 2025-09-27, filed 2025-10-31"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "EXMPL: 3 days stored, the last is 2025-06-04; up to date to 2025-06-04, Nasdaq"
        ),
        "{text}"
    );
    assert!(
        text.contains("AAPL: the source has no prices from"),
        "{text}"
    );
    // One question for the prices of both shares.
    let requests = desk.server.take_requests();
    let asked = requests.iter().filter(|path| path.contains("FROM+ohlcv"));
    assert_eq!(asked.count(), 1);
    assert_eq!(
        stored(&desk, "US:EXMPL"),
        [
            "2025-06-02 100 DoltHub",
            "2025-06-03 101.5 DoltHub",
            "2025-06-04 99.05 DoltHub"
        ]
    );

    let apple = "US:AAPL".parse().unwrap();
    let figures = desk
        .store
        .figures(&apple, Basis::Consolidated, None)
        .unwrap();
    let profit = figures
        .iter()
        .find(|f| f.figure.metric == Metric::NetProfitOwners);
    assert_eq!(profit.unwrap().figure.value.to_string(), "110000000000");
    let text = desk.shown(|store, out| show::figures(store, "aapl", None, None, out));
    assert!(text.contains("USD 110,000.00 mn"), "{text}");
    assert!(text.contains("0000000001-25-000020"), "{text}");
    let note = "Note: newer results to 2025-12-27, filed 2026-01-30 as form 10-Q, are at the SEC";
    assert!(text.contains(note), "{text}");
    let now: Timestamp = THURSDAY.parse().unwrap();
    let text = desk.shown(|store, out| prices::show(store, "EXMPL", 5, now, out));
    assert!(text.contains("3 days of prices in USD"), "{text}");
    assert!(!text.contains("STALE"), "{text}");
    // One year of results is not enough for a rating.
    let text = desk.shown(|store, out| rate::one(store, "AAPL", None, now, out));
    assert!(text.contains("The results of 3 full years"), "{text}");
    let text = desk.shown(|store, out| rate::all(store, None, now, out));
    assert!(text.contains("1 more company has prices"), "{text}");
}

/// A company that keeps its books in another currency needs an exchange rate,
/// and one from the United States does not.
#[tokio::test]
async fn exchange_rates_come_with_foreign_results() {
    let asked = |desk: &Desk| {
        let requests = desk.server.take_requests();
        requests.iter().any(|path| path.contains("eurofxref"))
    };
    let mut desk = Desk::new(&[]).await;
    desk.fetch_these(&["AAPL"], THURSDAY, None).await;
    assert!(!asked(&desk));
    let euros = SEC_RESULTS.replace("\"USD", "\"EUR");
    *desk.sec.lock().unwrap() = euros;
    let (_, text) = desk.fetch_these(&["AAPL"], THURSDAY, None).await;
    assert!(asked(&desk));
    assert!(
        text.contains("Exchange rates of 2025-06-04 from the European Central Bank"),
        "{text}"
    );
    let rate = desk.store.dollar_rate("EUR".parse().unwrap()).unwrap();
    assert_eq!(rate.unwrap().per_dollar.to_string(), "0.8");
}

/// The source has the prices of a day some hours after the exchanges close,
/// and none on a holiday.
#[tokio::test]
async fn late_days_in_the_united_states_are_asked_for_again() {
    let mut desk = Desk::new(&[]).await;
    let share = "US:EXMPL";
    desk.us
        .lock()
        .unwrap()
        .extend(steady("2025-06-02", 2, "100"));
    desk.fetch_these(&[share], THURSDAY, Some("2025-06-01"))
        .await;
    let asked_to = |desk: &Desk| {
        let history = desk.store.price_history(&share.parse().unwrap());
        history.unwrap().unwrap().asked_to.to_string()
    };
    assert_eq!(asked_to(&desk), "2025-06-03");
    desk.us
        .lock()
        .unwrap()
        .extend(steady("2025-06-04", 1, "101"));
    desk.fetch_these(&[share], THURSDAY, None).await;
    assert_eq!(asked_to(&desk), "2025-06-04");
    // Nothing comes any more, as when a share is no longer listed.
    desk.fetch_these(&[share], "2025-06-20T12:00:00Z", None)
        .await;
    assert_eq!(asked_to(&desk), "2025-06-14");
    assert_eq!(stored(&desk, share).len(), 3);
}

/// Halved prices of known days show a split, so everything is fetched again.
#[tokio::test]
async fn a_split_in_the_united_states_changes_the_whole_history() {
    let mut desk = Desk::new(&[]).await;
    let share = "US:EXMPL";
    desk.us
        .lock()
        .unwrap()
        .extend(steady("2025-01-01", 155, "100"));
    desk.fetch_these(&[share], THURSDAY, Some("2025-01-01"))
        .await;
    let count = stored(&desk, share).len();
    desk.us
        .lock()
        .unwrap()
        .extend(steady("2025-01-01", 156, "50"));
    let (outcome, text) = desk.fetch_these(&[share], FRIDAY, None).await;
    assert_eq!(outcome, Outcome::Good);
    assert!(
        text.contains("past prices have changed at the source"),
        "{text}"
    );
    let now = stored(&desk, share);
    assert_eq!(now.len(), count.min(99) + 1);
    assert!(now.iter().all(|bar| bar.contains(" 50 ")), "{now:?}");
}

/// Prices are stored in steps, the newest first.
#[tokio::test]
async fn a_long_history_in_the_united_states_comes_in_steps() {
    let mut desk = Desk::new(&[]).await;
    let share = "US:EXMPL";
    desk.us
        .lock()
        .unwrap()
        .extend(steady("2020-06-05", 1826, "100"));
    let (outcome, text) = desk.fetch_these(&[share], THURSDAY, None).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    let steps: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("older ones follow"))
        .collect();
    assert_eq!(
        steps,
        [
            "EXMPL: the prices from 2024-05-02 on are stored, older ones follow",
            "EXMPL: the prices from 2022-08-07 on are stored, older ones follow",
            "EXMPL: the prices from 2020-11-12 on are stored, older ones follow"
        ]
    );
    let history = desk.store.price_history(&share.parse().unwrap());
    let history = history.unwrap().unwrap();
    assert_eq!(history.asked_from, day("2020-06-05"));
    assert_eq!(history.wanted_from, None);
    // Every weekday, once.
    assert_eq!(history.days, 1304);
}

/// META was the symbol of a small fund before a company took it.
#[tokio::test]
async fn prices_of_another_owner_of_the_symbol_are_held_back() {
    let mut desk = Desk::new(&[]).await;
    let share = "US:EXMPL";
    let history = |desk: &Desk| {
        let history = desk.store.price_history(&share.parse().unwrap());
        history.unwrap().unwrap()
    };
    let trade = |desk: &Desk, first: &str, count: i32, close: &str| {
        let mut us = desk.us.lock().unwrap();
        us.extend(steady(first, count, close));
    };
    trade(&desk, "2025-01-06", 5, "12");
    trade(&desk, "2025-04-01", 65, "190");
    let (outcome, text) = desk.fetch_these(&[share], THURSDAY, None).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    assert!(
        text.contains(
            "5 days held back, from 2025-01-06: the close of 12 is from before a long pause that \
             ended on 2025-04-01"
        ),
        "{text}"
    );
    // Older prices are not even asked for, but the range is complete.
    assert!(!text.contains("older ones follow"), "{text}");
    let now = history(&desk);
    assert_eq!(now.first.unwrap().day, day("2025-04-01"));
    assert_eq!(now.asked_from, day("2020-06-05"));
    assert_eq!(now.wanted_from, None);

    // Later the symbol goes to a third company.
    trade(&desk, "2025-08-01", 8, "7");
    let later = "2025-08-08T12:00:00Z";
    let (outcome, text) = desk.fetch_these(&[share], later, None).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    let now = history(&desk);
    assert_eq!(now.first.unwrap().day, day("2025-08-01"));
    assert_eq!((now.days, now.wanted_from), (5, None));
}

/// The free source can be too busy to give all days at once.
#[tokio::test]
async fn a_busy_source_in_the_united_states_loses_nothing() {
    let mut desk = Desk::new(&[]).await;
    let share = "US:EXMPL";
    let history = |desk: &Desk| {
        let history = desk.store.price_history(&share.parse().unwrap());
        history.unwrap()
    };
    desk.us
        .lock()
        .unwrap()
        .extend(steady("2024-01-01", 521, "100"));
    let from = Some("2024-01-01");

    // Without the newest days there is nothing to store.
    *desk.busy_before.lock().unwrap() = Some(day("2025-06-04"));
    let (outcome, text) = desk.fetch_these(&[share], THURSDAY, from).await;
    assert_eq!(outcome, Outcome::Problems);
    assert!(text.contains("DoltHub took too long"), "{text}");
    assert_eq!(history(&desk), None);

    // The days without a gap up to the last one are stored.
    *desk.busy_before.lock().unwrap() = Some(day("2025-01-01"));
    let (outcome, text) = desk.fetch_these(&[share], THURSDAY, from).await;
    assert_eq!(outcome, Outcome::Problems);
    assert!(
        text.contains("run `stockstar fetch US:EXMPL` later"),
        "{text}"
    );
    let part = history(&desk).unwrap();
    assert!(part.asked_from >= day("2025-01-01") && part.asked_from < day("2025-02-15"));
    assert_eq!(part.asked_to, day("2025-06-04"));
    assert_eq!(part.wanted_from, Some(day("2024-01-01")));
    assert_eq!(part.first.unwrap().day, part.asked_from);

    // A split cannot be judged now, so the stored prices stay as they are.
    desk.us
        .lock()
        .unwrap()
        .extend(steady("2024-01-01", 522, "50"));
    *desk.busy_before.lock().unwrap() = Some(day("2025-05-01"));
    let (outcome, text) = desk.fetch_these(&[share], FRIDAY, None).await;
    assert_eq!(outcome, Outcome::Problems);
    assert!(text.contains("DoltHub took too long"), "{text}");
    let now = stored(&desk, share);
    assert!(now.iter().all(|bar| bar.contains(" 100 ")), "{now:?}");
    desk.us
        .lock()
        .unwrap()
        .extend(steady("2024-01-01", 522, "100"));

    // The next run goes on from there without being told to.
    *desk.busy_before.lock().unwrap() = None;
    desk.server.take_requests();
    let (outcome, text) = desk.fetch_these(&[share], FRIDAY, None).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    let whole = history(&desk).unwrap();
    assert_eq!(whole.asked_from, day("2024-01-01"));
    assert_eq!((whole.wanted_from, whole.days), (None, 374));
    let asked = desk.server.take_requests();
    assert!(asked.iter().all(|path| !path.contains("%272025-04-")));
    let (_, text) = desk.fetch_these(&[share], FRIDAY, None).await;
    assert!(!text.contains("busy"), "{text}");

    // After a split, a part of the new history does not replace the whole old one.
    desk.us
        .lock()
        .unwrap()
        .extend(steady("2024-01-01", 530, "50"));
    *desk.busy_before.lock().unwrap() = Some(day("2025-01-01"));
    let later = "2025-06-14T12:00:00Z";
    let (outcome, text) = desk.fetch_these(&[share], later, None).await;
    assert_eq!(outcome, Outcome::Problems);
    assert!(text.contains("DoltHub took too long"), "{text}");
    assert_eq!(history(&desk).unwrap(), whole);
    *desk.busy_before.lock().unwrap() = None;
    let (outcome, _) = desk.fetch_these(&[share], later, None).await;
    assert_eq!(outcome, Outcome::Good);
    let last = history(&desk).unwrap();
    assert_eq!(last.first.unwrap().close.to_string(), "50");
    assert!(last.days > whole.days);
}

#[tokio::test]
async fn a_symbol_stands_for_the_share_in_india_first() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.fetch(THURSDAY, Some("2025-06-01")).await;
    let id = |name: &str| shares::resolve(&desk.store, name).unwrap().id.to_string();
    assert_eq!(id("ANOTHER"), "INE002A01018");
    assert_eq!(id("us:another"), "US:ANOTHER");
    assert_eq!(id("500123"), "INE789C01016");
    assert_eq!(id("AAPL"), "US:AAPL");
}
