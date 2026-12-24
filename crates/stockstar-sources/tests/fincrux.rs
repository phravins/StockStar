#![allow(clippy::unwrap_used)]

use std::time::Duration;

use stockstar_core::{Basis, CollectedResults, EntityKind, Listing, Metric, Venue};
use stockstar_sources::{
    fincrux::{Fincrux, FincruxError},
    key::Key,
};

#[path = "support/fake_server.rs"]
mod fake_server;
use fake_server::FakeServer;

const KEY: &str = "made-up-key";

/// A made-up company with 100 crore shares of ₹2 and a small minority.
const COMPANY: &str = r#"{"success":"true","company":"Example Industries","trading_symbol":"EXAMPLEIND","data":{
"statement_type":"consolidated",
"top_ratios":{"Market Cap":"₹25,000Cr.","Current Price":"₹250","High / Low":"₹300 / ₹200","Face Value":"₹2.0"},
"quaterly_results":[["Category","Jun 2026","Sep 2026"],["Sales +","260","280"],["Net Profit","55","60"],["Raw PDF","",""]],
"profit_and_loss":[["Category","Mar 2023","Mar 2024","Mar 2025","Mar 2026","TTM"],
 ["Sales","800","900","1,000","1,100","1,160"],["Sales growth","","+13%","+11%","+10%",""],
 ["Net Profit","-4","160","200","220","225"],["EPS in Rs","-0.04","1.55","1.95","2.15","2.20"]],
"balance_sheet":[["Category","Mar 2023","Mar 2024","Mar 2025","Mar 2026","Sep 2026"],
 ["Equity Capital","180","200","200","200","200"],["Reserves","600","700","850","1,000","1,080"],
 ["Borrowings","300","250","200","150","140"],["Other Liabilities","120","150","150","151","160"],
 ["Total Liabilities","1,200","1,300","1,400","1,500","1,580"],["Total Assets","1,200","1,300","1,400","1,500","1,580"]],
"cash_flows":[["Category","Mar 2023","Mar 2024","Mar 2025","Mar 2026"],["Cash from Operating Activity","10","150","190","230"]],
"last_updated_at":"2026-12-20"}}"#;

fn share() -> Listing {
    Listing {
        id: "INE0SYNTH010".parse().unwrap(),
        symbol: "EXAMPLEIND".into(),
        name: "EXAMPLE INDUSTRIES LIMITED".into(),
        venue: Venue::NseAndBse,
        small: false,
        bse_code: None,
        cik: None,
    }
}

async fn ask(server: &FakeServer, name: &str) -> Result<CollectedResults, FincruxError> {
    let client = Fincrux::for_tests(&server.address, Key::new(KEY).unwrap()).unwrap();
    let share = Listing {
        name: name.into(),
        ..share()
    };
    client.results(&share, Basis::Consolidated).await
}

async fn read(body: String) -> CollectedResults {
    let server = FakeServer::start(move |_| (200, body.clone().into())).await;
    ask(&server, "EXAMPLE INDUSTRIES LIMITED").await.unwrap()
}

fn value(results: &CollectedResults, metric: Metric, period: &str) -> Option<String> {
    let period = period.parse().unwrap();
    let mut figures = results.figures.iter();
    let found = figures.find(|f| f.metric == metric && f.period == period)?;
    Some(found.value.to_string())
}

const FY24: &str = "2023-04-01..2024-03-31";
const FY25: &str = "2024-04-01..2025-03-31";
const FY26: &str = "2025-04-01..2026-03-31";

fn why(results: &CollectedResults, metric: Metric, title: &str) -> String {
    let mut held = results.held.iter();
    let found = held.find(|held| held.metric == metric && held.reason.contains(title));
    found.map_or(String::new(), |held| held.reason.clone())
}

#[tokio::test]
async fn crore_become_rupees() {
    let found = read(COMPANY.to_owned()).await;
    assert_eq!(found.entity_kind, EntityKind::General);
    let of = |metric, period| value(&found, metric, period).unwrap_or_default();
    assert_eq!(of(Metric::Revenue, FY26), "11000000000");
    assert_eq!(of(Metric::NetProfit, FY26), "2200000000");
    assert_eq!(of(Metric::BasicEps, FY26), "2.15");
    // A hundred crore shares earned 2.15 each.
    assert_eq!(of(Metric::NetProfitOwners, FY26), "2150000000");
    assert_eq!(of(Metric::CashFromOperations, FY26), "2300000000");
    assert_eq!(of(Metric::EquityOwners, "2026-03-31"), "12000000000");
    assert_eq!(of(Metric::Borrowings, "2026-09-30"), "1400000000");
    assert_eq!(of(Metric::SharesOutstanding, "2026-09-30"), "1000000000");
    assert_eq!(of(Metric::Revenue, "2026-07-01..2026-09-30"), "2800000000");
    assert_eq!(found.market_value.unwrap().to_string(), "250000000000");
    // The last twelve months are no financial year.
    let years = found.figures.iter().filter(|f| f.metric == Metric::Revenue);
    assert_eq!(years.count(), 6);
    assert_eq!(of(Metric::TotalAssets, "2026-03-31"), "");
}

#[tokio::test]
async fn what_does_not_fit_is_held_back() {
    let found = read(COMPANY.to_owned()).await;
    // The capital grew from 180 to 200 in that year.
    assert_eq!(value(&found, Metric::NetProfitOwners, FY24), None);
    assert!(why(&found, Metric::NetProfitOwners, "2024").contains("changed in this year"));

    let found = read(COMPANY.replace(r#""850""#, r#""851""#).replace(
        r#""1,400","1,500","1,580"],["#,
        r#""1,440","1,500","1,580"],["#,
    ))
    .await;
    assert_eq!(value(&found, Metric::EquityOwners, "2025-03-31"), None);
    assert!(why(&found, Metric::EquityOwners, "2025").contains("not equal"));

    // Rounding hides too much of a profit of 4 crore, but a loss stays a loss.
    let found = read(COMPANY.replace(r#""160""#, r#""4""#)).await;
    assert_eq!(value(&found, Metric::NetProfit, FY24), None);
    assert!(why(&found, Metric::NetProfit, "2024").contains("whole crore"));
    let loss = value(&found, Metric::NetProfit, "2022-04-01..2023-03-31");
    assert_eq!(loss.as_deref(), Some("-40000000"));

    // Earnings per share from before a split.
    let found = read(COMPANY.replace(r#""1.95""#, r#""9.75""#)).await;
    assert_eq!(value(&found, Metric::BasicEps, FY25), None);
    assert!(why(&found, Metric::BasicEps, "2025").contains("do not fit"));

    // Twice as many shares are traded as the balance sheet has.
    let found = read(COMPANY.replace("₹250\"", "₹125\"")).await;
    assert!(why(&found, Metric::SharesOutstanding, "2026").contains("2 times as many"));
    assert_eq!(value(&found, Metric::BasicEps, FY26), None);
    assert!(value(&found, Metric::Revenue, FY26).is_some());
}

#[tokio::test]
async fn a_year_of_another_length_is_left_out() {
    let found = read(COMPANY.replace(
        r#""Mar 2025","Mar 2026","TTM""#,
        r#""Mar 2025 15m","Mar 2026","TTM""#,
    ))
    .await;
    assert!(value(&found, Metric::Revenue, FY25).is_none());
    // The year after it is a full one again.
    assert!(value(&found, Metric::Revenue, FY26).is_some());
    // Small companies report every half year.
    let found = read(
        COMPANY
            .replace("Jun 2026", "Mar 2026\",\"\",\"")
            .replace("Mar 2026\",\"\",\"\",\"", "Mar 2026\",\""),
    )
    .await;
    let half = value(&found, Metric::Revenue, "2026-04-01..2026-09-30");
    assert_eq!(half.as_deref(), Some("2800000000"));
}

#[tokio::test]
async fn lenders_are_known_by_their_table() {
    let lender = COMPANY.replace(r#"["Sales growth"#, r#"["Financing Profit"#);
    let bank = lender.replace(r#"["Other Liabilities"#, r#"["Deposits"#);
    let cases = [
        (
            COMPANY.to_owned(),
            "EXAMPLE BANK LIMITED",
            EntityKind::General,
        ),
        (lender, "EXAMPLE FINANCE LIMITED", EntityKind::Nbfc),
        (bank, "EXAMPLE BANK LIMITED", EntityKind::Bank),
    ];
    for (body, name, kind) in cases {
        let server = FakeServer::start(move |_| (200, body.clone().into())).await;
        let found = ask(&server, name).await.unwrap();
        assert_eq!(found.entity_kind, kind);
        let sales = match kind {
            EntityKind::Bank => Metric::InterestEarned,
            _ => Metric::Revenue,
        };
        assert!(value(&found, sales, FY26).is_some());
    }
}

#[tokio::test]
async fn the_answer_has_to_be_about_the_same_share() {
    let other = COMPANY.replace("\"EXAMPLEIND\"", "\"OTHERCO\"");
    let server = FakeServer::start(move |_| (200, other.clone().into())).await;
    let error = ask(&server, "X").await.unwrap_err();
    assert!(matches!(error, FincruxError::OtherShare(_)), "{error:?}");
    let alone = COMPANY.replace("consolidated", "standalone");
    let server = FakeServer::start(move |_| (200, alone.clone().into())).await;
    let error = ask(&server, "X").await.unwrap_err();
    assert_eq!(
        error,
        FincruxError::BadResponse("it has standalone results".into())
    );
}

#[tokio::test]
async fn one_question_is_one_request_and_no_message_has_the_key() {
    let hour = Duration::from_secs(3600);
    let cases = [
        (403, "Invalid or inactive API key", FincruxError::BadKey),
        (404, "Not found.", FincruxError::NoResults),
        (
            429,
            "Request was throttled. Expected available in 3600 seconds.",
            FincruxError::UsedUp { wait: hour },
        ),
        (
            400,
            "made-up-key is odd",
            FincruxError::Refused("(your key) is odd".into()),
        ),
        (503, "", FincruxError::Unavailable(503)),
    ];
    for (status, detail, expected) in cases {
        let body = format!(r#"{{"detail":"{detail}"}}"#);
        let server = FakeServer::start(move |_| (status, body.clone().into())).await;
        let error = ask(&server, "X").await.unwrap_err();
        assert!(!format!("{error} {error:?}").contains(KEY));
        assert_eq!(error, expected);
        let wanted = "/api/financials/EXAMPLEIND?api_key=made-up-key&statement_type=consolidated";
        assert_eq!(server.take_requests(), [wanted]);
    }
    // Nothing listens there.
    let client = Fincrux::for_tests("http://127.0.0.1:9", Key::new(KEY).unwrap()).unwrap();
    let error = client
        .results(&share(), Basis::Standalone)
        .await
        .unwrap_err();
    assert!(matches!(error, FincruxError::Network(_)), "{error:?}");
    assert!(!format!("{error} {error:?}").contains(KEY));
}
