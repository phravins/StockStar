//! Rates made-up companies out of a real store.

use jiff::civil::{Date, Weekday};
use stockstar_core::{
    AccountingStandard, Currency, DailyBar, DateOrigin, EntityKind, Figure, FilingDate,
    FilingRecord, IsinOrigin, Metric, Period, PriceFetch, SourceKind, SourceRecord,
};
use stockstar_store::PriceUpdate;

use super::*;

/// 23 December 2026 in India.
pub const NOW: &str = "2026-12-23T06:00:00Z";
const ISIN: &str = "INE0SYNTH010";

fn date(raw: &str) -> Date {
    raw.parse().unwrap()
}

/// Files the results of one quarter together with those of its year. Amounts
/// are in crore.
fn file(store: &mut Store, basis: Basis, end: &str, figures: &[(Metric, i64)]) {
    let day = date(end);
    let start = |months: i32| {
        let after = day.tomorrow().unwrap();
        after.checked_sub(months.months()).unwrap()
    };
    let year = Period::duration(start(12), day).unwrap();
    let quarter = Period::duration(start(3), day).unwrap();
    let per_share = |metric| matches!(metric, Metric::BasicEps | Metric::FaceValue);
    let figure = |&(metric, value): &(Metric, i64)| Figure {
        metric,
        period: match metric {
            Metric::Revenue
            | Metric::NetProfitOwners
            | Metric::BasicEps
            | Metric::CashFromOperations => year,
            _ => Period::Instant(day),
        },
        value: Decimal::from(value * if per_share(metric) { 1 } else { 10_000_000 }),
        currency: Currency::INR,
        tag: "SomeTag".into(),
    };
    let record = FilingRecord {
        share: ISIN.parse().unwrap(),
        isin_origin: IsinOrigin::Filing,
        company_name: "Example Industries Limited".into(),
        symbol: Some("EXAMPLEIND".into()),
        entity_kind: EntityKind::General,
        basis,
        standard: AccountingStandard::IndAs,
        audited: Some(true),
        period: quarter,
        filed: FilingDate {
            date: day.saturating_add(40.days()),
            time: None,
            origin: DateOrigin::FileName,
        },
        accession: None,
        form: None,
        source: SourceRecord {
            kind: SourceKind::NseFiling,
            file_name: format!("{basis}-{end}.xml"),
            sha256: format!("{basis} {end}"),
            byte_len: 10,
            fetched_at: NOW.parse().unwrap(),
        },
        figures: figures.iter().map(figure).collect(),
        held: Vec::new(),
    };
    store.save_filing(&record, false).unwrap();
}

pub fn store_with_results(latest_profit: i64) -> Store {
    use Metric::*;
    let mut store = Store::open_in_memory().unwrap();
    let years = [("2024-03-31", 3500, 300), ("2025-03-31", 4000, 400)];
    for (end, revenue, profit) in years {
        let figures = [(Revenue, revenue), (NetProfitOwners, profit)];
        file(&mut store, Basis::Consolidated, end, &figures);
    }
    let latest = [
        (Revenue, 4600),
        (NetProfitOwners, latest_profit),
        (BasicEps, latest_profit / 100),
        (EquityOwners, 2300),
        (TotalEquity, 2400),
        (TotalLiabilities, 3600),
        (TotalAssets, 6000),
        (BorrowingsNonCurrent, 460),
        (BorrowingsCurrent, 230),
        (PaidUpEquity, 1000),
        (FaceValue, 10),
    ];
    file(&mut store, Basis::Consolidated, "2026-03-31", &latest);
    store
}

/// The price is 100 rupees on every weekday of two years.
pub fn trade(store: &mut Store) {
    let (first, last) = (date("2024-12-23"), date("2026-12-22"));
    let open = |day: &Date| !matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday);
    let days = first.series(1.day()).take_while(|day| *day <= last);
    let price = Decimal::ONE_HUNDRED;
    let bars = days.filter(open).map(|day| DailyBar {
        day,
        open: price,
        high: price,
        low: price,
        close: price,
        volume: 1,
    });
    let update = PriceUpdate {
        asked_from: first,
        asked_to: last,
        wanted_from: None,
        fetches: vec![PriceFetch {
            source: SourceKind::UpstoxApi,
            first_day: first,
            last_day: last,
            sha256: String::new(),
            byte_len: 0,
            fetched_at: NOW.parse().unwrap(),
            bars: bars.collect(),
            held: Vec::new(),
        }],
        replace: false,
        rescaled_on: None,
        other_closes: Default::default(),
        disputed: Vec::new(),
    };
    store.save_prices(&ISIN.parse().unwrap(), &update).unwrap();
}

fn full(store: &Store) -> String {
    let mut out = Vec::new();
    one(store, "exampleind", None, NOW.parse().unwrap(), &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

fn list(store: &Store) -> String {
    let mut out = Vec::new();
    all(store, None, NOW.parse().unwrap(), &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn the_account_shows_every_value_with_its_file() {
    let mut store = store_with_results(500);
    trade(&mut store);
    let text = full(&store);
    // 35% of 14/3, 25% of 14/3, 20% of 3 and 20% of 3.
    for part in [
        "★★★★☆  4.00 of 5, from 10 of 11 measures",
        "Cash behind the profit        left out       -   Year to 31 Mar 2026: Cash from",
        "Consolidated figures, Year to 31 Mar 2026, prices to 2026-12-22",
        "P/E                             20.00x       4",
        "Years with a loss               0 of 3       5",
        "Consolidated-2025-03-31.xml",
        "INR 4,600.00 cr",
        "STALE: the results to 2026-06-30 were due by 2026-08-14",
        "not investment advice",
    ] {
        assert!(text.contains(part), "{part} is not in\n{text}");
    }
    let line = list(&store);
    let line = line.lines().nth(1).unwrap();
    assert!(line.contains("★★★★☆") && line.contains("STALE"), "{line}");
    assert!(line.contains("10 of 11 measures; "), "{line}");
}

#[test]
fn a_rating_from_all_measures_says_nothing_of_them() {
    use Metric::*;
    let mut store = Store::open_in_memory().unwrap();
    let years = [
        ("2024-03-31", 300, 300),
        ("2025-03-31", 400, 500),
        ("2026-03-31", 500, 640),
    ];
    for (end, profit, cash) in years {
        let figures = [
            (Revenue, 4000),
            (NetProfitOwners, profit),
            (CashFromOperations, cash),
            (BasicEps, profit / 100),
            (EquityOwners, 2300),
            (TotalEquity, 2400),
            (TotalLiabilities, 3600),
            (TotalAssets, 6000),
            (BorrowingsNonCurrent, 460),
            (BorrowingsCurrent, 230),
            (PaidUpEquity, 1000),
            (FaceValue, 10),
        ];
        file(&mut store, Basis::Consolidated, end, &figures);
    }
    trade(&mut store);
    let text = full(&store);
    // 1,440 of cash for 1,200 of profit.
    assert!(
        text.contains("Cash behind the profit         120.00%       5"),
        "{text}"
    );
    assert!(!text.contains("measures"), "{text}");
    assert!(!list(&store).contains("measures"), "{text}");
}

#[test]
fn a_loss_is_named_as_the_reason_for_the_cap() {
    let mut store = store_with_results(-100);
    trade(&mut store);
    let text = full(&store);
    assert!(text.contains("★★☆☆☆"), "{text}");
    assert!(text.contains("there was no profit"), "{text}");
}

#[test]
fn without_a_rating_the_reasons_are_listed() {
    let mut store = store_with_results(500);
    let revenue = [(Metric::Revenue, 1)];
    file(&mut store, Basis::Standalone, "2026-03-31", &revenue);
    let text = full(&store);
    assert!(
        text.contains("No rating\n  - No daily prices are stored\n"),
        "{text}"
    );
    assert!(text.contains("--basis standalone"), "{text}");
    let line = list(&store);
    assert!(
        line.contains("no rating") && line.contains("No daily prices"),
        "{line}"
    );
}
