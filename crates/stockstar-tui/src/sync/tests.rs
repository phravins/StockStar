use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU16, Ordering},
    },
};

use super::*;
use crate::{
    ImportArgs,
    commands::{import, prices},
    fake_kite::{FakeKite, Request},
    vault::{Vault, memory::Memory},
};

const COMPANY: &str =
    include_str!("../../../stockstar-sources/tests/fixtures/ind_as_consolidated_q4.xml");
const BANK: &str = include_str!("../../../stockstar-sources/tests/fixtures/bank_standalone_q1.xml");
const SHARES: &str = "instrument_token,exchange_token,tradingsymbol,name,last_price,expiry,strike,tick_size,lot_size,instrument_type,segment,exchange
42,1,EXAMPLEIND,EXAMPLE INDUSTRIES,0,,,0.05,1,EQ,NSE,NSE
43,2,EXAMPLEBNK-BE,EXAMPLE BANK,0,,,0.05,1,EQ,NSE,NSE
44,3,EXAMPLE-SG,A BOND,0,,,0.05,1,EQ,NSE,NSE
";

/// The closing prices that the stand-in for Kite knows.
type Market = Arc<Mutex<BTreeMap<Date, String>>>;

/// A store with one company, a stand-in for Kite, and a login to it.
struct Desk {
    store: Store,
    fake: FakeKite,
    market: Market,
    /// The HTTP status of price requests.
    status: Arc<AtomicU16>,
    vault: Vault<Memory>,
}

fn day(raw: &str) -> Date {
    raw.parse().unwrap()
}

fn candles(market: &BTreeMap<Date, String>, request: &Request) -> String {
    let [from, to] = ["from", "to"].map(|name| day(&request.fields[name][..10]));
    let rows = market.range(from..=to).map(|(day, close)| {
        format!(r#"["{day}T00:00:00+0530",{close},{close},{close},{close},9]"#)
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
        let fake = FakeKite::start(move |request| match request.path.as_str() {
            "/instruments/NSE" => (200, SHARES.to_owned()),
            _ => match code.load(Ordering::SeqCst) {
                200 => (200, candles(&shared.lock().unwrap(), request)),
                code => (
                    code,
                    r#"{"message":"","error_type":"TokenException"}"#.to_owned(),
                ),
            },
        })
        .await;
        let vault = Vault(Memory::default());
        vault
            .save_session(&Session {
                api_key: "key".into(),
                access_token: "token".to_owned().into(),
                ends_at: "2099-01-01T00:00:00Z".parse().unwrap(),
            })
            .unwrap();
        let mut desk = Self {
            store: Store::open_in_memory().unwrap(),
            fake,
            market,
            status,
            vault,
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
    async fn fetch(&mut self, now: &str, from: Option<&str>) -> Result<(Outcome, String)> {
        let kite = Kite::for_tests(&self.fake.address).unwrap();
        let (now, from) = (now.parse().unwrap(), from.map(day));
        let mut out = Vec::new();
        let outcome =
            prices::fetch(&mut self.store, &self.vault, kite, &[], from, now, &mut out).await?;
        Ok((outcome, String::from_utf8(out).unwrap()))
    }

    /// The day ranges that were asked for since the last call.
    fn asked(&self) -> Vec<String> {
        let requests = self.fake.take_requests();
        let prices = requests.iter().filter(|r| r.path.ends_with("/day"));
        prices
            .map(|r| [&r.fields["from"][..10], &r.fields["to"][..10]].join(" to "))
            .collect()
    }

    fn stored(&self) -> Vec<String> {
        let companies = self.store.companies().unwrap();
        let bars = self.store.latest_prices(&companies[0].isin, 100).unwrap();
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
/// 20:00 in India on that Wednesday.
const WEDNESDAY: &str = "2025-06-04T14:30:00Z";

#[test]
fn a_day_is_complete_in_the_evening() {
    let last = |now: &str| last_complete_day(now.parse().unwrap()).to_string();
    assert_eq!(last("2025-06-04T12:29:00Z"), "2025-06-03"); // 17:59 in India
    assert_eq!(last("2025-06-04T12:30:00Z"), "2025-06-04"); // 18:00
    assert_eq!(last("2025-06-04T18:30:00Z"), "2025-06-04"); // midnight, a new day
}

#[tokio::test]
async fn a_second_run_fetches_only_missing_days() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    let (outcome, text) = desk.fetch(WEDNESDAY, Some("2025-06-01")).await.unwrap();
    assert_eq!(outcome, Outcome::Good, "{text}");
    assert!(
        text.contains(r#"matched by symbol to Kite's EXAMPLEIND, "EXAMPLE INDUSTRIES""#),
        "{text}"
    );
    assert_eq!(desk.asked(), ["2025-06-01 to 2025-06-04"]);
    assert_eq!(
        desk.stored(),
        ["2025-06-02 100", "2025-06-03 101.5", "2025-06-04 99.05"]
    );

    // On the same evening nothing is missing, so nothing at all is sent, and
    // no login is needed.
    let session = desk.vault.session().unwrap().unwrap();
    desk.vault.forget_session().unwrap();
    let (outcome, text) = desk.fetch(WEDNESDAY, None).await.unwrap();
    assert_eq!(outcome, Outcome::Good);
    assert!(text.contains("up to date"), "{text}");
    assert!(desk.fake.take_requests().is_empty());
    desk.vault.save_session(&session).unwrap();

    // Two days later, only the days since the last stored one are asked for.
    desk.trade(&[("2025-06-05", "98"), ("2025-06-06", "97")]);
    let (_, text) = desk.fetch("2025-06-06T14:30:00Z", None).await.unwrap();
    assert_eq!(desk.asked(), ["2025-06-04 to 2025-06-06"]);
    assert_eq!(desk.stored().len(), 5, "{text}");

    // Over the weekend one request finds no new prices, and is not repeated.
    desk.fetch("2025-06-08T14:30:00Z", None).await.unwrap();
    assert_eq!(desk.asked(), ["2025-06-06 to 2025-06-08"]);
    desk.fetch("2025-06-08T15:30:00Z", None).await.unwrap();
    assert!(desk.fake.take_requests().is_empty());
}

#[tokio::test]
async fn an_unfinished_day_is_not_stored() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    // 11:30 in India on Wednesday, while the market is open.
    desk.fetch("2025-06-04T06:00:00Z", Some("2025-06-01"))
        .await
        .unwrap();
    assert_eq!(desk.asked(), ["2025-06-01 to 2025-06-03"]);
    assert_eq!(desk.stored().len(), 2);
}

#[tokio::test]
async fn earlier_days_can_be_added() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.trade(&[("2025-05-30", "96")]);
    desk.fetch(WEDNESDAY, Some("2025-06-01")).await.unwrap();
    desk.asked();
    desk.fetch(WEDNESDAY, Some("2025-05-28")).await.unwrap();
    assert_eq!(desk.asked(), ["2025-05-28 to 2025-06-02"]);
    assert_eq!(desk.stored().len(), 4);
    // A later start than the stored one asks for nothing.
    desk.fetch(WEDNESDAY, Some("2025-06-03")).await.unwrap();
    assert!(desk.asked().is_empty());
}

#[tokio::test]
async fn changed_history_is_fetched_again_in_full() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.fetch(WEDNESDAY, Some("2025-06-01")).await.unwrap();
    desk.asked();
    // A split halves every past price at the source.
    desk.trade(&[
        ("2025-06-02", "50"),
        ("2025-06-03", "50.75"),
        ("2025-06-04", "49.525"),
        ("2025-06-05", "51"),
    ]);
    let (outcome, text) = desk.fetch("2025-06-05T14:30:00Z", None).await.unwrap();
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
}

#[tokio::test]
async fn an_empty_answer_is_not_remembered() {
    let mut desk = Desk::new(&[]).await;
    let (outcome, text) = desk.fetch(WEDNESDAY, Some("2025-06-01")).await.unwrap();
    assert_eq!(outcome, Outcome::Problems);
    assert!(text.contains("nothing was changed"), "{text}");
    desk.trade(&THREE_DAYS);
    desk.fetch(WEDNESDAY, Some("2025-06-01")).await.unwrap();
    assert_eq!(desk.stored().len(), 3);

    // Nor does it wipe what is stored.
    desk.market.lock().unwrap().clear();
    let (outcome, _) = desk.fetch("2025-06-05T14:30:00Z", None).await.unwrap();
    assert_eq!((outcome, desk.stored().len()), (Outcome::Problems, 3));
}

#[tokio::test]
async fn failures_change_nothing_and_say_what_to_do() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.fetch(WEDNESDAY, Some("2025-06-01")).await.unwrap();
    let before = desk.stored();

    desk.status.store(403, Ordering::SeqCst);
    let error = desk.fetch("2025-06-05T14:30:00Z", None).await.unwrap_err();
    assert!(
        error.to_string().contains("run `stockstar login`"),
        "{error}"
    );

    desk.status.store(503, Ordering::SeqCst);
    let (outcome, text) = desk.fetch("2025-06-05T14:30:00Z", None).await.unwrap();
    assert_eq!(outcome, Outcome::Problems);
    assert!(text.contains("not available now"), "{text}");
    assert_eq!(desk.stored(), before);

    desk.vault.forget_session().unwrap();
    let error = desk.fetch("2025-06-05T14:30:00Z", None).await.unwrap_err();
    assert!(error.to_string().contains("not logged in"), "{error}");
}

#[tokio::test]
async fn a_shorter_history_does_not_replace_a_longer_one() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.fetch(WEDNESDAY, Some("2025-06-01")).await.unwrap();
    let before = desk.stored();
    // As when a share is listed anew under another number.
    *desk.market.lock().unwrap() = BTreeMap::from([(day("2025-06-05"), "51".to_owned())]);
    let (outcome, text) = desk.fetch("2025-06-05T14:30:00Z", None).await.unwrap();
    assert_eq!(outcome, Outcome::Problems);
    assert!(text.contains("now start on 2025-06-05"), "{text}");
    assert_eq!(desk.stored(), before);
}

#[tokio::test]
async fn a_share_in_another_series_is_found() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    desk.import(
        "BANKING_1_25072025183000_WEB.xml",
        BANK,
        Some("INE0TESTB012"),
    );
    let (outcome, text) = desk.fetch(WEDNESDAY, Some("2025-06-01")).await.unwrap();
    assert_eq!(outcome, Outcome::Good, "{text}");
    let expected = r#"EXAMPLEBNK: matched by symbol to Kite's EXAMPLEBNK-BE, "EXAMPLE BANK""#;
    assert!(text.contains(expected), "{text}");
    let requests = desk.fake.take_requests();
    assert!(
        requests
            .iter()
            .any(|r| r.path == "/instruments/historical/43/day")
    );
}

#[tokio::test]
async fn one_unknown_company_does_not_stop_the_others() {
    let mut desk = Desk::new(&THREE_DAYS).await;
    let bank = BANK.replace(">EXAMPLEBNK<", ">EXAMPLE<");
    desk.import(
        "BANKING_1_25072025183000_WEB.xml",
        &bank,
        Some("INE0TESTB012"),
    );
    let (outcome, text) = desk.fetch(WEDNESDAY, Some("2025-06-01")).await.unwrap();
    assert_eq!(outcome, Outcome::Problems);
    assert!(
        text.contains("EXAMPLE: Kite lists no NSE share with this symbol"),
        "{text}"
    );
    assert!(
        text.contains("EXAMPLEIND: 3 days stored, the last is 2025-06-04"),
        "{text}"
    );
}
