//! The two services that need a key of the user.

use stockstar_core::rating::Verdict;

use super::*;
use crate::commands::results::{FromService, from_service};

const US: &str = "US:EXMPL";
/// 23 December 2026, a Wednesday.
const WINTER: &str = "2026-12-23T12:00:00Z";

/// The answer of Twelve Data, which has the days in the question.
fn series(market: &BTreeMap<Date, String>, path: &str) -> (u16, String) {
    let part = |name: &str| {
        let (_, rest) = path.split_once(&format!("{name}=")).unwrap();
        day(rest.split('&').next().unwrap())
    };
    let days = market.range(part("start_date")..part("end_date"));
    let values = days.map(|(day, close)| {
        format!(
            r#"{{"datetime":"{day}","open":"{close}","high":"{close}","low":"{close}","close":"{close}","volume":"9"}}"#
        )
    });
    let values: Vec<String> = values.collect();
    if values.is_empty() {
        let why = r#"{"code":400,"message":"No data is available on the specified dates.","status":"error"}"#;
        return (400, why.into());
    }
    let meta = r#""symbol":"EXMPL","interval":"1day","currency":"USD","exchange_timezone":"America/New_York","exchange":"NASDAQ","mic_code":"XNGS","type":"Common Stock""#;
    let values = values.join(",");
    (
        200,
        format!(r#"{{"meta":{{{meta}}},"values":[{values}],"status":"ok"}}"#),
    )
}

/// The same price on every weekday of so many days.
fn weekdays(first: &str, count: i32, close: &str) -> Vec<(Date, String)> {
    let mut days = steady(first, count, close);
    days.retain(|(day, _)| day.weekday().to_monday_zero_offset() < 5);
    days
}

impl Desk {
    /// With keys, and with these answers of the two services.
    async fn with_services(
        prices: &[(&str, &str)],
        answer: impl FnMut(&str) -> (u16, String) + Send + 'static,
    ) -> Self {
        let mut desk = Self::new(prices).await;
        desk.has_keys = true;
        *desk.services.lock().unwrap() = Some(Box::new(answer));
        desk
    }

    /// With the same prices in the United States at both sources.
    async fn abroad(prices: Vec<(Date, String)>) -> (Self, Closes) {
        let fast = Closes::default();
        fast.lock().unwrap().extend(prices.clone());
        let there = Arc::clone(&fast);
        let answer = move |path: &str| series(&there.lock().unwrap(), path);
        let desk = Self::with_services(&[], answer).await;
        desk.us.lock().unwrap().extend(prices);
        (desk, fast)
    }

    fn answer_with(&self, status: u16, text: &str) {
        let answer = (status, text.to_owned());
        *self.services.lock().unwrap() = Some(Box::new(move |_| answer.clone()));
    }

    /// How often each source was asked for prices in the United States: the
    /// fast one and the open one.
    fn questions(&self) -> (usize, usize) {
        let requests = self.server.take_requests();
        assert!(requests.iter().all(|path| !path.contains("made-up-fast")));
        let count = |part: &str| requests.iter().filter(|path| path.contains(part)).count();
        (count("/time_series"), count("FROM+ohlcv"))
    }

    fn source(&self) -> Option<SourceKind> {
        let history = self.store.price_history(&US.parse().unwrap()).unwrap();
        history.and_then(|history| history.source)
    }

    async fn compare(&mut self) -> String {
        let dolthub = self.sources().dolthub;
        let share = shares::resolve(&self.store, US).unwrap();
        let mut out = Vec::new();
        let outcome = compare_later(&mut self.store, &dolthub, &[share], &mut out).await;
        assert_eq!(outcome.unwrap(), Outcome::Good);
        String::from_utf8(out).unwrap()
    }
}

#[tokio::test]
async fn with_a_key_all_years_come_at_once_and_are_compared_later() {
    let (mut desk, _) = Desk::abroad(weekdays("2015-06-05", 3653, "100")).await;
    let (outcome, text) = desk.fetch_these(&[US], THURSDAY, None).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    assert!(!text.contains("made-up-fast"), "{text}");
    // One question for the prices, and one for the last split.
    assert_eq!(desk.questions(), (2, 0));
    assert_eq!(desk.source(), Some(SourceKind::TwelveData));
    let share = US.parse().unwrap();
    let history = desk.store.price_history(&share).unwrap().unwrap();
    assert_eq!((history.days, history.wanted_from), (2609, None));

    // The open source has another price on one day of the last year.
    let far = day("2025-05-20");
    desk.us.lock().unwrap().insert(far, "102".into());
    assert!(is_comparison_due(&desk.store, &share).unwrap());
    let text = desk.compare().await;
    assert!(
        text.contains(
            "EXMPL: 261 days compared with DoltHub, 1 differs by more than 1%, from 2025-05-20: \
             100 here and 102 there"
        ),
        "{text}"
    );
    assert_eq!(desk.questions().0, 0);
    let history = desk.store.price_history(&share).unwrap().unwrap();
    assert_eq!(history.compared_days, 261);
    assert_eq!(history.disputed[0].day, far);
    // The price stays as it was, and a week goes by before the next question.
    assert!(!is_comparison_due(&desk.store, &share).unwrap());
    let now: Timestamp = THURSDAY.parse().unwrap();
    let text = desk.shown(|store, out| prices::show(store, US, 3, now, out));
    assert!(text.contains("DoltHub"), "{text}");
    let days = stored(&desk, US);
    assert_eq!(days.last().unwrap(), "2025-06-04 100 Twelve Data");
}

#[tokio::test]
async fn a_split_between_two_fetches_brings_all_prices_anew() {
    let (mut desk, fast) = Desk::abroad(weekdays("2025-01-01", 155, "100")).await;
    desk.fetch_these(&[US], THURSDAY, Some("2025-01-01")).await;
    fast.lock()
        .unwrap()
        .extend(weekdays("2025-01-01", 156, "50"));
    let (_, text) = desk.fetch_these(&[US], FRIDAY, Some("2025-01-01")).await;
    assert!(
        text.contains("past prices have changed at the source"),
        "{text}"
    );
    let days = stored(&desk, US);
    assert!(days.iter().all(|bar| bar.contains(" 50 ")), "{days:?}");
    let history = desk.store.price_history(&US.parse().unwrap()).unwrap();
    assert_eq!(history.unwrap().rescaled_on, Some(day("2025-06-05")));
}

#[tokio::test]
async fn the_open_source_helps_out() {
    let (mut desk, _) = Desk::abroad(steady("2025-01-01", 155, "100")).await;
    let from = Some("2025-01-01");
    // A share that the fast source does not have.
    let unknown = r#"{"code":404,"message":"symbol not found","status":"error"}"#;
    desk.answer_with(200, unknown);
    let (outcome, text) = desk.fetch_these(&[US], THURSDAY, from).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    assert_eq!(desk.source(), Some(SourceKind::DoltHub));

    // No more requests, and a key that is not valid any more.
    for (code, why, said) in [
        (
            429,
            "You have run out of API credits for the day",
            "used up",
        ),
        (401, "apikey is incorrect: made-up-fast", "does not accept"),
    ] {
        let (mut desk, _) = Desk::abroad(steady("2025-01-01", 155, "100")).await;
        let answer = format!(r#"{{"code":{code},"message":"{why}","status":"error"}}"#);
        desk.answer_with(200, &answer);
        let (outcome, text) = desk.fetch_these(&[US], THURSDAY, from).await;
        assert_eq!(outcome, Outcome::Good, "{text}");
        assert!(
            text.contains(said) && !text.contains("made-up-fast"),
            "{text}"
        );
        assert_eq!(desk.source(), Some(SourceKind::DoltHub));
    }
}

#[tokio::test]
async fn a_fast_history_waits_for_the_fast_source() {
    let (mut desk, _) = Desk::abroad(steady("2025-01-01", 156, "100")).await;
    let from = Some("2025-01-01");
    desk.fetch_these(&[US], THURSDAY, from).await;
    desk.questions();
    let used_up = r#"{"code":429,"message":"out of API credits for the day","status":"error"}"#;
    desk.answer_with(200, used_up);
    let (outcome, text) = desk.fetch_these(&[US], FRIDAY, from).await;
    assert_eq!(outcome, Outcome::Problems, "{text}");
    assert_eq!(desk.questions().1, 0);
    let days = stored(&desk, US);
    assert_eq!(days.last().unwrap(), "2025-06-04 100 Twelve Data");
}

#[tokio::test]
async fn a_new_key_replaces_the_prices_of_the_open_source() {
    let (mut desk, _) = Desk::abroad(weekdays("2025-01-01", 156, "100")).await;
    let from = Some("2025-01-01");
    desk.has_keys = false;
    desk.fetch_these(&[US], THURSDAY, from).await;
    assert_eq!(desk.source(), Some(SourceKind::DoltHub));
    desk.has_keys = true;
    desk.fetch_these(&[US], FRIDAY, from).await;
    assert_eq!(desk.source(), Some(SourceKind::TwelveData));
    let days = stored(&desk, US);
    let history = desk.store.price_history(&US.parse().unwrap()).unwrap();
    assert_eq!(history.unwrap().days, 112);
    assert!(days.iter().all(|bar| bar.ends_with("Twelve Data")));
}

/// A made-up company with 100 crore shares of ₹2.
fn india(symbol: &str) -> String {
    format!(
        r#"{{"success":"true","company":"Example","trading_symbol":"{symbol}","data":{{
"top_ratios":{{"Market Cap":"₹25,000Cr.","Current Price":"₹250","Face Value":"₹2.0"}},
"quaterly_results":[["Category","Jun 2026","Sep 2026"],["Sales +","260","280"],["Net Profit","55","60"]],
"profit_and_loss":[["Category","Mar 2023","Mar 2024","Mar 2025","Mar 2026"],
 ["Sales","800","900","1,000","1,100"],["Net Profit","120","160","200","220"],["EPS in Rs","1.20","1.60","2.00","2.20"]],
"balance_sheet":[["Category","Mar 2023","Mar 2024","Mar 2025","Mar 2026"],
 ["Equity Capital","200","200","200","200"],["Reserves","600","700","850","1,000"],
 ["Borrowings","280","250","200","150"],["Other Liabilities","120","150","150","150"],
 ["Total Liabilities","1,200","1,300","1,400","1,500"],["Total Assets","1,200","1,300","1,400","1,500"]],
"cash_flows":[["Category","Mar 2023","Mar 2024","Mar 2025","Mar 2026"],["Cash from Operating Activity","130","150","190","230"]]}}}}"#
    )
}

const NONE: &str = r#"{"detail":"Company not found"}"#;

/// The questions about results in India since the last call.
fn asked_for_results(desk: &Desk) -> Vec<String> {
    let requests = desk.server.take_requests();
    let asked = requests
        .iter()
        .filter(|path| path.contains("/api/financials/"));
    let asked = asked.map(|path| {
        assert!(path.contains("api_key=made-up-slow"));
        let basis = path.rsplit('=').next().unwrap();
        let symbol = path.split(['/', '?']).nth(3).unwrap();
        format!("{symbol} {basis}")
    });
    asked.collect()
}

#[tokio::test]
async fn results_in_india_come_by_themselves_and_say_from_where() {
    let prices = steady("2024-12-23", 730, "250");
    let desk = Desk::with_services(&[], |_| (200, india("EXAMPLEIND")));
    let mut desk = desk.await;
    desk.market.lock().unwrap().extend(prices);
    let share = shares::resolve(&desk.store, "INE0SYNTH010").unwrap();
    let now: Timestamp = WINTER.parse().unwrap();
    // Without a key nothing is asked, and nothing is said.
    desk.has_keys = false;
    let (_, text) = desk.fetch(WINTER, None).await;
    assert!(!text.contains("Fincrux"), "{text}");
    assert!(asked_for_results(&desk).is_empty());

    desk.has_keys = true;
    let (outcome, text) = desk.fetch(WINTER, None).await;
    assert_eq!(outcome, Outcome::Good, "{text}");
    assert!(
        text.contains(
            "EXAMPLEIND: Consolidated results of 4 years from Fincrux, the latest to 2026-09-30; \
             data service, not the official filing"
        ),
        "{text}"
    );
    assert!(!text.contains("made-up-slow"), "{text}");
    assert_eq!(asked_for_results(&desk), ["EXAMPLEIND consolidated"]);
    let state = from_service(&desk.store, &share, now).unwrap();
    assert_eq!(state, FromService::UpToDate);
    // The few requests of a day are not used for what is there already.
    desk.fetch(WINTER, None).await;
    assert!(asked_for_results(&desk).is_empty());

    let text = desk.shown(|store, out| rate::one(store, "EXAMPLEIND", None, now, out));
    assert!(
        text.contains("data service, not the official filing"),
        "{text}"
    );
    assert!(text.contains("of 5"), "{text}");
    let text = desk.shown(|store, out| rate::all(store, None, now, out));
    assert!(
        text.contains("data service, not the official filing"),
        "{text}"
    );
    let text = desk.shown(|store, out| show::figures(store, "EXAMPLEIND", None, None, out));
    assert!(text.contains("Fincrux"), "{text}");
    // The one official file of the company is not mixed in.
    assert!(!text.contains("INDAS_1"), "{text}");

    // In the middle of January the results to December can be there.
    let state = |time: &str| from_service(&desk.store, &share, time.parse().unwrap()).unwrap();
    assert_eq!(state("2027-01-15T12:00:00Z"), FromService::UpToDate);
    assert_eq!(state("2027-01-16T12:00:00Z"), FromService::Due);
}

#[tokio::test]
async fn a_company_without_group_results_has_those_of_its_own() {
    let desk = Desk::with_services(&[], |path| match path.contains("consolidated") {
        true => (404, NONE.into()),
        false => (200, india("EXAMPLEIND")),
    });
    let mut desk = desk.await;
    let (_, text) = desk.fetch(WINTER, None).await;
    assert!(text.contains("Standalone results of 4 years"), "{text}");
    let both = ["EXAMPLEIND consolidated", "EXAMPLEIND standalone"];
    assert_eq!(asked_for_results(&desk), both);

    // One that the service does not know is asked about again in two weeks.
    desk.answer_with(404, NONE);
    let share = shares::resolve(&desk.store, "BOTH").unwrap();
    desk.store
        .add_companies(std::slice::from_ref(&share))
        .unwrap();
    let (outcome, text) = desk.fetch_these(&["BOTH"], WINTER, None).await;
    assert!(
        text.contains("BOTH: no results: Fincrux has no such results"),
        "{text}"
    );
    // That it has no prices either is a problem, but not this one.
    assert_eq!(outcome, Outcome::Problems, "{text}");
    assert_eq!(asked_for_results(&desk).len(), 2);
    let state = from_service(&desk.store, &share, WINTER.parse().unwrap()).unwrap();
    assert_eq!(state, FromService::HasNone(day("2027-01-06")));
}

#[tokio::test]
async fn used_up_requests_are_waited_for() {
    let busy = r#"{"detail":"Request was throttled. Expected available in 3600 seconds."}"#;
    let desk = Desk::with_services(&[], move |_| (429, busy.into()));
    let mut desk = desk.await;
    let names = ["EXAMPLEIND", "BOTH"];
    let (outcome, text) = desk.fetch_these(&names, WINTER, None).await;
    assert_eq!(outcome, Outcome::Problems, "no prices are there: {text}");
    assert!(
        text.contains("the free requests of today at Fincrux are used up"),
        "{text}"
    );
    // The second company is not even asked about, and neither is anything else
    // within that hour.
    assert_eq!(asked_for_results(&desk).len(), 1);
    let (_, text) = desk.fetch_these(&names, "2026-12-23T12:59:00Z", None).await;
    assert!(
        text.contains("it goes on after 23 Dec, 18:30 in India"),
        "{text}"
    );
    assert!(asked_for_results(&desk).is_empty());
    desk.answer_with(200, &india("EXAMPLEIND"));
    desk.fetch_these(&names, "2026-12-23T13:01:00Z", None).await;
    let mut asked = asked_for_results(&desk);
    asked.sort();
    assert_eq!(asked, ["BOTH consolidated", "EXAMPLEIND consolidated"]);
    // The answer about another company is not used.
    let share = shares::resolve(&desk.store, "BOTH").unwrap();
    assert!(desk.store.collected(&share.id).unwrap().is_none());
}

#[tokio::test]
async fn a_company_only_on_bse_is_not_asked_about() {
    let desk = Desk::with_services(&[], |_| (200, india("ONLYBSE")));
    let mut desk = desk.await;
    desk.fetch_these(&["ONLYBSE"], WINTER, None).await;
    assert!(asked_for_results(&desk).is_empty());
    let share = shares::resolve(&desk.store, "ONLYBSE").unwrap();
    let state = from_service(&desk.store, &share, WINTER.parse().unwrap()).unwrap();
    assert_eq!(state, FromService::NotCovered);
}

#[tokio::test]
async fn official_files_win_when_they_hold_three_years() {
    use crate::commands::rate::tests::{NOW, store_with_results, trade};
    let now: Timestamp = NOW.parse().unwrap();
    let source = Desk::with_services(&[], |_| (200, india("EXAMPLEIND"))).await;
    let share = Listing {
        id: "INE0SYNTH010".parse().unwrap(),
        symbol: "EXAMPLEIND".into(),
        name: "EXAMPLE INDUSTRIES LIMITED".into(),
        venue: Venue::NseAndBse,
        small: false,
        bse_code: None,
        cik: None,
    };
    let mut store = store_with_results(460);
    trade(&mut store);
    let company = store.find_companies("INE0SYNTH010").unwrap().remove(0);
    let before = rate::rate(&store, &company, None, now).unwrap().unwrap().1;
    let fincrux = source.sources().fincrux.unwrap();
    let mut out = Vec::new();
    let answer = results::ask(&mut store, &fincrux, &share, now, &mut out).await;
    answer.unwrap().unwrap();
    let after = rate::rate(&store, &company, None, now).unwrap().unwrap().1;
    assert!(!rate::is_from_service(&after));
    assert_eq!(before.verdict, after.verdict);
    let found = show::figures_in_force(&store, &company, None, None);
    assert!(found.unwrap().unwrap().service.is_none());
    // Without them the service has the word, and says so.
    let desk = Desk::with_services(&[], |_| (200, india("EXAMPLEIND")));
    let mut desk = desk.await;
    desk.market
        .lock()
        .unwrap()
        .extend(steady("2024-12-23", 730, "250"));
    desk.fetch(WINTER, None).await;
    let company = desk.store.find_companies("INE0SYNTH010").unwrap().remove(0);
    let rated = rate::rate(&desk.store, &company, None, now)
        .unwrap()
        .unwrap()
        .1;
    assert!(rate::is_from_service(&rated));
    assert!(matches!(rated.verdict, Verdict::Rated { .. }), "{rated:?}");
}
