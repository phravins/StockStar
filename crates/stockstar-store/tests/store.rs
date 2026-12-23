#![allow(clippy::unwrap_used)]

use jiff::civil::Date;
use stockstar_core::{
    AccountingStandard, Basis, Currency, DailyBar, DateOrigin, EntityKind, Figure, FilingDate,
    FilingRecord, HeldBar, HeldFact, Isin, IsinOrigin, Metric, PriceFetch, SourceKind,
    SourceRecord,
};
use stockstar_store::{PriceUpdate, Saved, Store, StoreError};

const COMPANY: &str = "INE0SYNTH010";
const OTHER: &str = "INE0OTHER012";
const Q4: &str = "2025-01-01..2025-03-31";
const Q1: &str = "2025-04-01..2025-06-30";

fn isin(raw: &str) -> Isin {
    raw.parse().unwrap()
}

fn date(raw: &str) -> Date {
    raw.parse().unwrap()
}

/// `file` stands in for the file's content, so a new name is a new file.
fn filing(file: &str, period: &str, filed: &str, figures: &[(Metric, &str, &str)]) -> FilingRecord {
    FilingRecord {
        isin: isin(COMPANY),
        isin_origin: IsinOrigin::Filing,
        company_name: "Example Industries Limited".into(),
        symbol: Some("EXAMPLEIND".into()),
        entity_kind: EntityKind::General,
        basis: Basis::Consolidated,
        standard: AccountingStandard::IndAs,
        audited: Some(true),
        period: period.parse().unwrap(),
        filed: FilingDate {
            date: date(filed),
            time: None,
            origin: DateOrigin::User,
        },
        source: SourceRecord {
            kind: SourceKind::NseFiling,
            file_name: file.into(),
            sha256: format!("hash of {file}"),
            byte_len: 10,
            fetched_at: "2026-12-22T10:00:00Z".parse().unwrap(),
        },
        figures: figures
            .iter()
            .map(|(metric, period, value)| Figure {
                metric: *metric,
                period: period.parse().unwrap(),
                value: value.parse().unwrap(),
                currency: Currency::INR,
                tag: "SomeTag".into(),
            })
            .collect(),
        held: Vec::new(),
    }
}

fn revenue(store: &Store, period: &str, as_of: Option<&str>) -> Option<String> {
    let figures = store
        .figures(&isin(COMPANY), Basis::Consolidated, as_of.map(date))
        .unwrap();
    let wanted = period.parse().unwrap();
    let mut found = figures
        .iter()
        .filter(|f| f.figure.metric == Metric::Revenue && f.figure.period == wanted);
    let first = found.next().map(|f| f.figure.value.to_string());
    assert!(found.next().is_none(), "one value per metric and period");
    first
}

#[test]
fn gives_back_exactly_what_was_stored() {
    let mut store = Store::open_in_memory().unwrap();
    let mut original = filing(
        "a.xml",
        Q4,
        "2025-04-25",
        &[
            (Metric::Revenue, Q4, "3328610000000.07"),
            (Metric::TotalAssets, "2025-03-31", "-0.1"),
        ],
    );
    original.filed = FilingDate {
        date: date("2025-04-25"),
        time: "18:30:00".parse().ok(),
        origin: DateOrigin::FileName,
    };
    original.held = vec![HeldFact {
        metric: Metric::NetProfit,
        tag: "ProfitLossForPeriod".into(),
        reason: "two values".into(),
    }];
    assert_eq!(
        store.save_filing(&original, false).unwrap(),
        Saved::Stored { version: 1 }
    );

    let figures = store
        .figures(&original.isin, Basis::Consolidated, None)
        .unwrap();
    assert_eq!(figures.len(), 2);
    for stored in &figures {
        assert!(original.figures.contains(&stored.figure));
        assert_eq!(stored.filed, original.filed);
        assert_eq!(stored.standard, original.standard);
        assert_eq!(stored.sha256, original.source.sha256);
        assert_eq!(stored.fetched_at, original.source.fetched_at);
    }
    let filings = store.filings(&original.isin).unwrap();
    assert_eq!(filings[0].held, original.held);
    assert_eq!(
        (filings[0].period, filings[0].figures),
        (original.period, 2)
    );
}

#[test]
fn the_same_file_is_stored_once() {
    let mut store = Store::open_in_memory().unwrap();
    let first = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    store.save_filing(&first, false).unwrap();
    assert_eq!(
        store.save_filing(&first, false).unwrap(),
        Saved::AlreadyStored {
            isin: isin(COMPANY),
            version: 1
        }
    );
    assert_eq!(store.filings(&isin(COMPANY)).unwrap().len(), 1);
}

#[test]
fn a_restated_filing_is_a_new_version() {
    let mut store = Store::open_in_memory().unwrap();
    let first = filing(
        "a.xml",
        Q4,
        "2025-04-25",
        &[(Metric::Revenue, Q4, "100"), (Metric::OtherIncome, Q4, "5")],
    );
    let restated = filing("b.xml", Q4, "2025-05-10", &[(Metric::Revenue, Q4, "90")]);
    store.save_filing(&first, false).unwrap();
    assert_eq!(
        store.save_filing(&restated, false).unwrap(),
        Saved::Stored { version: 2 }
    );

    assert_eq!(revenue(&store, Q4, None).as_deref(), Some("90"));
    // A value dropped by the restatement is not filled in from the old version.
    let now = store
        .figures(&isin(COMPANY), Basis::Consolidated, None)
        .unwrap();
    assert_eq!(now.len(), 1);
    // The earlier version is still what was known before the restatement.
    assert_eq!(
        revenue(&store, Q4, Some("2025-05-09")).as_deref(),
        Some("100")
    );
    assert_eq!(revenue(&store, Q4, Some("2025-04-24")), None);
}

#[test]
fn filing_date_decides_and_not_import_order() {
    let mut store = Store::open_in_memory().unwrap();
    let mut restated = filing("b.xml", Q4, "2025-05-10", &[(Metric::Revenue, Q4, "90")]);
    restated.company_name = "New Name Limited".into();
    let first = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    store.save_filing(&restated, false).unwrap();
    store.save_filing(&first, false).unwrap();
    assert_eq!(revenue(&store, Q4, None).as_deref(), Some("90"));
    assert_eq!(store.companies().unwrap()[0].name, "New Name Limited");
}

#[test]
fn a_later_filing_can_restate_an_earlier_period() {
    let mut store = Store::open_in_memory().unwrap();
    let q4 = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    let q1 = filing(
        "b.xml",
        Q1,
        "2025-07-20",
        &[(Metric::Revenue, Q1, "120"), (Metric::Revenue, Q4, "95")],
    );
    store.save_filing(&q4, false).unwrap();
    store.save_filing(&q1, false).unwrap();
    assert_eq!(revenue(&store, Q4, None).as_deref(), Some("95"));
    assert_eq!(
        revenue(&store, Q4, Some("2025-06-01")).as_deref(),
        Some("100")
    );
    assert_eq!(revenue(&store, Q1, None).as_deref(), Some("120"));
}

#[test]
fn standalone_and_consolidated_stay_apart() {
    let mut store = Store::open_in_memory().unwrap();
    let group = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    let mut alone = filing("b.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "60")]);
    alone.basis = Basis::Standalone;
    store.save_filing(&group, false).unwrap();
    assert_eq!(
        store.save_filing(&alone, false).unwrap(),
        Saved::Stored { version: 1 }
    );
    assert_eq!(revenue(&store, Q4, None).as_deref(), Some("100"));
}

#[test]
fn replacing_corrects_a_wrong_isin_or_layout() {
    let mut store = Store::open_in_memory().unwrap();
    let mut wrong = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    wrong.isin = isin(OTHER);
    wrong.isin_origin = IsinOrigin::User;
    store.save_filing(&wrong, false).unwrap();

    let mut right = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    right.isin_origin = IsinOrigin::User;
    right.entity_kind = EntityKind::Nbfc;
    assert_eq!(
        store.save_filing(&right, true).unwrap(),
        Saved::Replaced { version: 1 }
    );
    let companies = store.companies().unwrap();
    assert_eq!(companies.len(), 1);
    assert_eq!(
        (companies[0].isin.as_str(), companies[0].entity_kind),
        (COMPANY, EntityKind::Nbfc)
    );
    assert_eq!(
        store
            .figures(&right.isin, Basis::Consolidated, None)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_typed_isin_must_agree_with_the_stored_symbol() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .save_filing(&filing("a.xml", Q4, "2025-04-25", &[]), false)
        .unwrap();

    let mut typed = filing("b.xml", Q1, "2025-07-20", &[]);
    typed.isin = isin(OTHER);
    typed.isin_origin = IsinOrigin::User;
    assert!(matches!(
        store.save_filing(&typed, false),
        Err(StoreError::SymbolHasOtherIsin { .. })
    ));
    // Nothing is left behind by the refused filing.
    assert_eq!(store.companies().unwrap().len(), 1);

    // An ISIN stated by the file is believed: ISINs change after a split.
    typed.isin_origin = IsinOrigin::Filing;
    store.save_filing(&typed, false).unwrap();
    assert_eq!(store.find_companies("exampleind").unwrap().len(), 2);
    assert_eq!(store.find_companies(OTHER).unwrap().len(), 1);
    assert!(store.find_companies("").unwrap().is_empty());
}

#[test]
fn a_failed_save_leaves_nothing_behind() {
    let mut store = Store::open_in_memory().unwrap();
    let repeated = [
        (Metric::TotalAssets, "2025-03-31", "1"),
        (Metric::TotalAssets, "2025-03-31", "2"),
    ];
    assert!(
        store
            .save_filing(&filing("a.xml", Q4, "2025-04-25", &repeated), false)
            .is_err()
    );
    assert!(store.companies().unwrap().is_empty());
}

#[test]
fn data_survives_reopening_and_newer_databases_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stockstar.db");
    let record = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    Store::open(&path)
        .unwrap()
        .save_filing(&record, false)
        .unwrap();
    assert_eq!(
        revenue(&Store::open(&path).unwrap(), Q4, None).as_deref(),
        Some("100")
    );

    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", 999).unwrap();
    drop(db);
    assert!(matches!(
        Store::open(&path),
        Err(StoreError::TooNew { found: 999, .. })
    ));
}

fn prices(first: &str, last: &str, bars: &[(&str, &str)]) -> PriceUpdate {
    let bars = bars.iter().map(|(day, close)| {
        let close = close.parse().unwrap();
        DailyBar {
            day: date(day),
            open: close,
            high: close,
            low: close,
            close,
            volume: 7,
        }
    });
    PriceUpdate {
        asked_from: date(first),
        asked_to: date(last),
        fetches: vec![PriceFetch {
            source: SourceKind::UpstoxApi,
            first_day: date(first),
            last_day: date(last),
            sha256: format!("hash of {first}"),
            byte_len: 10,
            fetched_at: "2026-12-22T10:00:00Z".parse().unwrap(),
            bars: bars.collect(),
            held: Vec::new(),
        }],
        replace: false,
        rescaled_on: None,
    }
}

fn store_with_company() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store
        .save_filing(&filing("a.xml", Q4, "2025-04-25", &[]), false)
        .unwrap();
    store
}

fn closes(store: &Store) -> Vec<String> {
    let bars = store.latest_prices(&isin(COMPANY), 100).unwrap();
    bars.iter()
        .map(|b| format!("{} {}", b.bar.day, b.bar.close))
        .collect()
}

#[test]
fn prices_add_up_and_keep_their_source() {
    let mut store = store_with_company();
    let company = isin(COMPANY);
    assert_eq!(store.price_history(&company).unwrap(), None);

    let mut first = prices(
        "2025-04-01",
        "2025-04-04",
        &[("2025-04-01", "10.5"), ("2025-04-03", "11")],
    );
    let held = HeldBar {
        day: date("2025-04-02"),
        reason: "a price is zero or negative".into(),
    };
    first.fetches[0].held = vec![held.clone()];
    store.save_prices(&company, &first).unwrap();
    // The next request overlaps by one day, which is stored once.
    let next = prices(
        "2025-04-03",
        "2025-04-07",
        &[("2025-04-03", "11"), ("2025-04-07", "12")],
    );
    store.save_prices(&company, &next).unwrap();

    assert_eq!(
        closes(&store),
        ["2025-04-01 10.5", "2025-04-03 11", "2025-04-07 12"]
    );
    let history = store.price_history(&company).unwrap().unwrap();
    assert_eq!(
        (history.asked_from, history.asked_to),
        (date("2025-04-01"), date("2025-04-07"))
    );
    assert_eq!((history.days, history.held), (3, vec![held]));
    assert_eq!(history.first.unwrap().day, date("2025-04-01"));
    assert_eq!(history.last.unwrap().day, date("2025-04-07"));

    let bars = store.latest_prices(&company, 2).unwrap();
    assert_eq!(bars.len(), 2);
    assert_eq!(
        (bars[0].source, bars[0].sha256.as_str()),
        (SourceKind::UpstoxApi, "hash of 2025-04-01")
    );
    assert_eq!(bars[1].sha256, "hash of 2025-04-03");
}

#[test]
fn replacing_prices_leaves_none_of_the_old_ones() {
    let mut store = store_with_company();
    let old = prices(
        "2025-04-01",
        "2025-04-04",
        &[("2025-04-01", "10"), ("2025-04-03", "11")],
    );
    store.save_prices(&isin(COMPANY), &old).unwrap();
    let mut new = prices("2025-04-02", "2025-04-04", &[("2025-04-03", "5.5")]);
    new.replace = true;
    store.save_prices(&isin(COMPANY), &new).unwrap();
    assert_eq!(closes(&store), ["2025-04-03 5.5"]);
    let history = store.price_history(&isin(COMPANY)).unwrap().unwrap();
    assert_eq!(history.asked_from, date("2025-04-02"));
}

#[test]
fn the_day_of_a_new_scale_is_kept() {
    let mut store = store_with_company();
    let mut update = prices("2025-04-01", "2025-04-04", &[("2025-04-01", "10")]);
    let mut save = |replace: bool, rescaled_on: Option<&str>| {
        update.replace = replace;
        update.rescaled_on = rescaled_on.map(date);
        store.save_prices(&isin(COMPANY), &update).unwrap();
        let history = store.price_history(&isin(COMPANY)).unwrap().unwrap();
        history.rescaled_on.map(|day| day.to_string())
    };
    assert_eq!(save(false, None), None);
    let first = Some("2025-04-04".to_owned());
    assert_eq!(save(true, Some("2025-04-04")), first);
    // Neither more days nor a corrected history make it forgotten.
    assert_eq!(save(false, None), first);
    assert_eq!(save(true, None), first);
    assert_eq!(save(true, Some("2025-05-05")), Some("2025-05-05".into()));
}

#[test]
fn prices_can_be_read_from_a_day_on() {
    let mut store = store_with_company();
    let days = [
        ("2025-04-01", "10"),
        ("2025-04-03", "11"),
        ("2025-04-04", "12"),
    ];
    let update = prices("2025-04-01", "2025-04-04", &days);
    store.save_prices(&isin(COMPANY), &update).unwrap();
    let since = store
        .prices_since(&isin(COMPANY), date("2025-04-02"))
        .unwrap();
    let days: Vec<_> = since.iter().map(|bar| bar.day.to_string()).collect();
    assert_eq!(days, ["2025-04-03", "2025-04-04"]);
}

#[test]
fn reading_a_filing_again_keeps_the_prices_unless_the_company_changes() {
    let mut store = store_with_company();
    let bars = prices("2025-04-01", "2025-04-04", &[("2025-04-01", "10")]);
    store.save_prices(&isin(COMPANY), &bars).unwrap();

    let mut again = filing("a.xml", Q4, "2025-04-25", &[]);
    store.save_filing(&again, true).unwrap();
    assert_eq!(closes(&store).len(), 1);

    // The file turns out to belong to another company, so this one goes.
    again.isin = isin(OTHER);
    store.save_filing(&again, true).unwrap();
    assert_eq!(store.price_history(&isin(COMPANY)).unwrap(), None);
    assert!(closes(&store).is_empty());
}
