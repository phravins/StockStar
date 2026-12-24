#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use jiff::{Timestamp, civil::Date};
use stockstar_core::{
    AccountingStandard, Basis, CollectedResults, Currency, DailyBar, DateOrigin, Disputed,
    EntityKind, EuroRate, Figure, FilingDate, FilingRecord, HeldBar, HeldFact, IsinOrigin, Listing,
    Market, Metric, PriceFetch, RateFetch, ShareId, SourceKind, SourceRecord, Venue,
};
use stockstar_store::{PriceUpdate, Saved, Store, StoreError};

const COMPANY: &str = "INE0SYNTH010";
const OTHER: &str = "INE0OTHER012";
const Q4: &str = "2025-01-01..2025-03-31";
const Q1: &str = "2025-04-01..2025-06-30";

fn share(raw: &str) -> ShareId {
    raw.parse().unwrap()
}

fn date(raw: &str) -> Date {
    raw.parse().unwrap()
}

/// `file` stands in for the file's content, so a new name is a new file.
fn filing(file: &str, period: &str, filed: &str, figures: &[(Metric, &str, &str)]) -> FilingRecord {
    FilingRecord {
        share: share(COMPANY),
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
        accession: None,
        form: None,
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
        .figures(&share(COMPANY), Basis::Consolidated, as_of.map(date))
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
        .figures(&original.share, Basis::Consolidated, None)
        .unwrap();
    assert_eq!(figures.len(), 2);
    for stored in &figures {
        assert!(original.figures.contains(&stored.figure));
        assert_eq!(stored.filed, original.filed);
        assert_eq!(stored.standard, original.standard);
        assert_eq!(stored.sha256, original.source.sha256);
        assert_eq!(stored.fetched_at, original.source.fetched_at);
    }
    let filings = store.filings(&original.share).unwrap();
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
            share: share(COMPANY),
            version: 1
        }
    );
    assert_eq!(store.filings(&share(COMPANY)).unwrap().len(), 1);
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
        .figures(&share(COMPANY), Basis::Consolidated, None)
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
    wrong.share = share(OTHER);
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
        (companies[0].share.as_str(), companies[0].entity_kind),
        (COMPANY, Some(EntityKind::Nbfc))
    );
    assert_eq!(
        store
            .figures(&right.share, Basis::Consolidated, None)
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
    typed.share = share(OTHER);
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
        wanted_from: None,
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
        other_closes: BTreeMap::new(),
        disputed: Vec::new(),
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
    let bars = store.latest_prices(&share(COMPANY), 100).unwrap();
    bars.iter()
        .map(|b| format!("{} {}", b.bar.day, b.bar.close))
        .collect()
}

#[test]
fn prices_add_up_and_keep_their_source() {
    let mut store = store_with_company();
    let company = share(COMPANY);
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
    store.save_prices(&share(COMPANY), &old).unwrap();
    let mut new = prices("2025-04-02", "2025-04-04", &[("2025-04-03", "5.5")]);
    new.replace = true;
    store.save_prices(&share(COMPANY), &new).unwrap();
    assert_eq!(closes(&store), ["2025-04-03 5.5"]);
    let history = store.price_history(&share(COMPANY)).unwrap().unwrap();
    assert_eq!(history.asked_from, date("2025-04-02"));
}

#[test]
fn the_day_of_a_new_scale_is_kept() {
    let mut store = store_with_company();
    let mut update = prices("2025-04-01", "2025-04-04", &[("2025-04-01", "10")]);
    let mut save = |replace: bool, rescaled_on: Option<&str>| {
        update.replace = replace;
        update.rescaled_on = rescaled_on.map(date);
        store.save_prices(&share(COMPANY), &update).unwrap();
        let history = store.price_history(&share(COMPANY)).unwrap().unwrap();
        history.rescaled_on.map(|day| day.to_string())
    };
    assert_eq!(save(false, None), None);
    let first = Some("2025-04-04".to_owned());
    assert_eq!(save(true, Some("2025-04-04")), first);
    // Neither more days nor a corrected history make it forgotten.
    assert_eq!(save(false, None), first);
    assert_eq!(save(true, None), first);
    assert_eq!(save(true, Some("2025-05-05")), Some("2025-05-05".into()));
    // Older prices can bring an older split with them.
    assert_eq!(save(false, Some("2024-02-02")), Some("2025-05-05".into()));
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
    store.save_prices(&share(COMPANY), &update).unwrap();
    let since = store
        .prices_since(&share(COMPANY), date("2025-04-02"))
        .unwrap();
    let days: Vec<_> = since.iter().map(|bar| bar.day.to_string()).collect();
    assert_eq!(days, ["2025-04-03", "2025-04-04"]);
}

#[test]
fn reading_a_filing_again_keeps_the_prices_unless_the_company_changes() {
    let mut store = store_with_company();
    let bars = prices("2025-04-01", "2025-04-04", &[("2025-04-01", "10")]);
    store.save_prices(&share(COMPANY), &bars).unwrap();

    let mut again = filing("a.xml", Q4, "2025-04-25", &[]);
    store.save_filing(&again, true).unwrap();
    assert_eq!(closes(&store).len(), 1);

    // The file turns out to belong to another company, so this one goes.
    again.share = share(OTHER);
    store.save_filing(&again, true).unwrap();
    assert_eq!(store.price_history(&share(COMPANY)).unwrap(), None);
    assert!(closes(&store).is_empty());
}

const LISTED: &str = "2026-12-22T10:00:00Z";

fn listing(isin_text: &str, symbol: &str, name: &str) -> Listing {
    Listing {
        id: share(isin_text),
        symbol: symbol.into(),
        name: name.into(),
        venue: Venue::NseAndBse,
        small: false,
        bse_code: None,
        cik: None,
    }
}

#[test]
fn the_closest_matches_come_first() {
    let mut store = Store::open_in_memory().unwrap();
    assert_eq!(store.listings_date(Market::India).unwrap(), None);
    let shares = [
        listing(COMPANY, "TATASTEEL", "TATA STEEL LTD"),
        listing(OTHER, "TATA", "SOME OTHER COMPANY LTD"),
        listing("INE002A01018", "STEELCITY", "STEEL CITY OF TATA LTD"),
    ];
    store
        .save_listings(Market::India, &shares, LISTED.parse().unwrap())
        .unwrap();
    let search = |text: &str| -> Vec<String> {
        let found = store.search_listings(text, 10).unwrap();
        found.into_iter().map(|share| share.symbol).collect()
    };
    assert_eq!(search(" tata "), ["TATA", "TATASTEEL", "STEELCITY"]);
    assert_eq!(search("steel tata"), ["STEELCITY", "TATASTEEL"]);
    assert_eq!(search("100%"), Vec::<String>::new());
    assert_eq!(store.listing("tatasteel").unwrap(), Some(shares[0].clone()));
    assert_eq!(
        store.listings_date(Market::India).unwrap(),
        LISTED.parse().ok()
    );
}

#[test]
fn a_share_can_have_prices_and_no_results() {
    let mut store = Store::open_in_memory().unwrap();
    let listed = listing(COMPANY, "EXAMPLEIND", "EXAMPLE INDUSTRIES LTD");
    store
        .save_listings(
            Market::India,
            std::slice::from_ref(&listed),
            LISTED.parse().unwrap(),
        )
        .unwrap();
    store.add_companies(&[listed]).unwrap();
    store
        .save_prices(
            &share(COMPANY),
            &prices("2025-04-01", "2025-04-02", &[("2025-04-01", "10")]),
        )
        .unwrap();
    let company = store.find_companies("exampleind").unwrap().remove(0);
    assert_eq!((company.entity_kind, company.filings), (None, 0));

    // A filing gives it a kind and a proper name. Reading that file again for
    // another company leaves the prices alone.
    let mut file = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    file.isin_origin = IsinOrigin::User;
    store.save_filing(&file, false).unwrap();
    let company = store.find_companies(COMPANY).unwrap().remove(0);
    assert_eq!(company.entity_kind, Some(EntityKind::General));
    assert_eq!(company.name, "Example Industries Limited");
    file.share = share(OTHER);
    store.save_filing(&file, true).unwrap();
    let company = store.find_companies(COMPANY).unwrap().remove(0);
    assert_eq!((company.entity_kind, company.filings), (None, 0));
    assert_eq!(company.name, "EXAMPLE INDUSTRIES LTD");
    assert_eq!(
        store.price_history(&company.share).unwrap().unwrap().days,
        1
    );
}

/// The same company before and after a split: only the last characters differ.
#[test]
fn filings_follow_a_share_to_its_new_isin() {
    let (old, new) = ("INE002A01018", "INE002A01026");
    let mut store = Store::open_in_memory().unwrap();
    let mut first = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    first.share = share(old);
    store.save_filing(&first, false).unwrap();
    store
        .save_prices(
            &first.share,
            &prices("2025-04-01", "2025-04-02", &[("2025-04-01", "10")]),
        )
        .unwrap();

    let listed = listing(new, "NEWNAME", "EXAMPLE INDUSTRIES LTD");
    store
        .save_listings(Market::India, &[listed], LISTED.parse().unwrap())
        .unwrap();
    let companies = store.companies().unwrap();
    assert_eq!(companies.len(), 1);
    assert_eq!(companies[0].share.as_str(), new);
    assert_eq!(companies[0].symbol.as_deref(), Some("NEWNAME"));
    assert_eq!(store.price_history(&share(old)).unwrap(), None);
    assert_eq!(store.price_history(&share(new)).unwrap(), None);

    // An old filing that comes later goes to the new ISIN as well.
    let mut second = filing("b.xml", Q1, "2025-07-25", &[(Metric::Revenue, Q1, "30")]);
    second.share = share(old);
    store.save_filing(&second, false).unwrap();
    let mut third = filing("c.xml", Q4, "2025-05-25", &[(Metric::Revenue, Q4, "101")]);
    third.share = share(new);
    assert_eq!(
        store.save_filing(&third, false).unwrap(),
        Saved::Stored { version: 2 }
    );
    let filings = store.filings(&share(new)).unwrap();
    let origins: Vec<_> = filings
        .iter()
        .map(|f| (f.file_name.as_str(), f.isin_origin))
        .collect();
    assert_eq!(origins.len(), 3);
    assert!(origins.contains(&("a.xml", IsinOrigin::Former)));
    assert!(origins.contains(&("b.xml", IsinOrigin::Former)));
    assert!(origins.contains(&("c.xml", IsinOrigin::Filing)));
}

#[test]
fn days_are_judged_again_with_every_fetch() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .save_filing(&filing("a.xml", Q4, "2025-04-25", &[]), false)
        .unwrap();
    let days = ["2025-04-01", "2025-04-02", "2025-04-03", "2025-04-04"];
    store.save_market_days(&days.map(date)).unwrap();
    let bars = [(days[0], "10"), (days[1], "20"), (days[3], "10")];
    let mut update = prices(days[0], days[3], &bars);
    update
        .other_closes
        .insert(date(days[0]), "1".parse().unwrap());
    store.save_prices(&share(COMPANY), &update).unwrap();
    let history = store.price_history(&share(COMPANY)).unwrap().unwrap();
    assert_eq!(
        (history.days, history.compared_days, history.missing_days),
        (3, 1, 1)
    );

    // Now the second day turns out to be wrong, and BSE has the last day too.
    let mut update = prices(days[0], days[3], &[(days[0], "10"), (days[3], "10")]);
    update.fetches[0].held.push(HeldBar {
        day: date(days[1]),
        reason: "wrong".into(),
    });
    update
        .other_closes
        .insert(date(days[3]), "1".parse().unwrap());
    store.save_prices(&share(COMPANY), &update).unwrap();
    let history = store.price_history(&share(COMPANY)).unwrap().unwrap();
    assert_eq!(
        (history.days, history.compared_days, history.missing_days),
        (2, 2, 1)
    );
    assert_eq!(history.held.len(), 1);

    // And then it is corrected.
    store
        .save_prices(
            &share(COMPANY),
            &prices(days[1], days[1], &[(days[1], "10")]),
        )
        .unwrap();
    let history = store.price_history(&share(COMPANY)).unwrap().unwrap();
    assert_eq!((history.days, history.held.len()), (3, 0));
}

/// One filing of a company in the United States, from a file with all of them.
fn sec_filing(
    accession: &str,
    period: &str,
    filed: &str,
    figures: &[(Metric, &str, &str)],
) -> FilingRecord {
    let mut record = filing("CIK0000000001.json", period, filed, figures);
    record.share = share("US:EXMPL");
    record.symbol = Some("EXMPL".into());
    record.standard = AccountingStandard::UsGaap;
    record.accession = Some(accession.into());
    record.source.kind = SourceKind::SecEdgar;
    for figure in &mut record.figures {
        figure.currency = Currency::USD;
    }
    record
}

#[test]
fn one_file_can_hold_all_filings_of_a_company() {
    const YEAR: &str = "2024-01-01..2024-12-31";
    const BEFORE: &str = "2023-01-01..2023-12-31";
    let mut store = Store::open_in_memory().unwrap();
    let first = [
        (Metric::Revenue, BEFORE, "90"),
        (Metric::NetProfitOwners, BEFORE, "9"),
    ];
    let second = [
        (Metric::Revenue, YEAR, "100"),
        (Metric::NetProfitOwners, YEAR, "10"),
        (Metric::Revenue, BEFORE, "91"),
    ];
    // A correction that repeats one figure only.
    let correction = [(Metric::Revenue, YEAR, "101")];
    let mut filings = vec![
        sec_filing("0-24-1", BEFORE, "2024-02-01", &first),
        sec_filing("0-25-1", YEAR, "2025-02-01", &second),
    ];
    assert_eq!(store.replace_filings(&filings, None).unwrap(), 2);
    filings.push(sec_filing("0-25-2", YEAR, "2025-03-01", &correction));
    assert_eq!(store.replace_filings(&filings, None).unwrap(), 1);
    assert_eq!(store.replace_filings(&filings, None).unwrap(), 0);
    assert_eq!(store.replace_filings(&[], None).unwrap(), 0);

    let company = share("US:EXMPL");
    let known = |as_of: Option<&str>| -> Vec<(String, String)> {
        let figures = store
            .figures(&company, Basis::Consolidated, as_of.map(date))
            .unwrap();
        let text = figures.iter().map(|stored| {
            assert_eq!(stored.figure.currency, Currency::USD);
            (stored.figure.value.to_string(), stored.file_name.clone())
        });
        text.collect()
    };
    let pair = |value: &str, file: &str| (value.to_owned(), file.to_owned());
    assert_eq!(
        known(None),
        [
            pair("101", "0-25-2"),
            pair("10", "0-25-1"),
            pair("91", "0-25-1"),
            pair("9", "0-24-1"),
        ]
    );
    assert_eq!(
        known(Some("2024-12-31")),
        [pair("90", "0-24-1"), pair("9", "0-24-1")]
    );
    // The first value for 2023 was another one.
    let figures = store.figures(&company, Basis::Consolidated, None).unwrap();
    let before: Vec<_> = figures.iter().map(|stored| stored.before).collect();
    let earlier = |value: &str| Some(value.parse().unwrap());
    assert_eq!(before, [earlier("100"), None, earlier("90"), None]);
    let versions: Vec<u32> = store
        .filings(&company)
        .unwrap()
        .iter()
        .map(|filing| filing.version)
        .collect();
    assert_eq!(versions, [2, 1, 1]);
}

#[test]
fn a_symbol_can_be_used_in_two_countries() {
    let mut store = Store::open_in_memory().unwrap();
    let india = [
        listing(COMPANY, "EXMPL", "EXAMPLE INDUSTRIES LTD"),
        Listing {
            venue: Venue::Bse,
            bse_code: Some("512345".into()),
            ..listing(OTHER, "OTHER", "OTHER EXAMPLE LTD")
        },
    ];
    let us = [
        Listing {
            venue: Venue::Nasdaq,
            cik: Some(1),
            ..listing("US:EXMPL", "EXMPL", "Example Inc.")
        },
        listing("US:ONLY", "ONLY", "Only Example Inc."),
    ];
    let at = LISTED.parse().unwrap();
    store.save_listings(Market::UnitedStates, &us, at).unwrap();
    store.save_listings(Market::India, &india, at).unwrap();
    assert_eq!(store.listings(Market::UnitedStates).unwrap(), us);
    assert_eq!(store.listings(Market::India).unwrap(), india);
    let id = |name: &str| store.listing(name).unwrap().map(|found| found.id);
    assert_eq!(id("exmpl"), Some(share(COMPANY)));
    assert_eq!(id("us:exmpl"), Some(share("US:EXMPL")));
    assert_eq!(id("only"), Some(share("US:ONLY")));
    assert_eq!(id("512345"), Some(share(OTHER)));
    let found = store.search_listings("exmpl", 10).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].id, share(COMPANY));
}

#[test]
fn the_form_of_the_last_yearly_results_is_known() {
    let mut store = Store::open_in_memory().unwrap();
    let filing = |number: &str, form: &str, audited: bool, period: &str, filed: &str| {
        let figures = [(Metric::Revenue, period, "100")];
        let mut filing = sec_filing(number, period, filed, &figures);
        filing.form = Some(form.to_owned());
        filing.audited = Some(audited);
        filing
    };
    let filings = [
        filing("0-1", "20-F", true, "2023-01-01..2023-12-31", "2024-04-01"),
        filing(
            "0-2",
            "10-K/A",
            true,
            "2024-01-01..2024-12-31",
            "2025-02-01",
        ),
        filing("0-3", "10-Q", false, "2025-01-01..2025-03-31", "2025-05-01"),
    ];
    store.replace_filings(&filings, None).unwrap();
    let company = store.companies().unwrap().remove(0);
    assert_eq!(company.yearly_form.as_deref(), Some("10-K"));
    let forms = store.filings(&company.share).unwrap().into_iter();
    let forms: Vec<_> = forms.filter_map(|filing| filing.form).collect();
    assert_eq!(forms, ["10-Q", "10-K/A", "20-F"]);
}

#[test]
fn a_dollar_has_the_rate_of_the_last_day() {
    let mut store = Store::open_in_memory().unwrap();
    let rates = |day: &str, rates: &[(&str, &str)]| RateFetch {
        rates: rates
            .iter()
            .map(|(currency, per_euro)| EuroRate {
                currency: currency.parse().unwrap(),
                per_euro: per_euro.parse().unwrap(),
                day: date(day),
            })
            .collect(),
        sha256: "ab".into(),
        fetched_at: LISTED.parse().unwrap(),
    };
    let yen = |store: &Store| store.dollar_rate("JPY".parse().unwrap()).unwrap();
    assert_eq!(yen(&store), None);
    let days = [
        rates("2026-12-22", &[("USD", "1.25"), ("JPY", "200")]),
        rates("2026-12-21", &[("USD", "1.25"), ("JPY", "100")]),
    ];
    for fetch in &days {
        store.save_rates(fetch).unwrap();
        store.save_rates(fetch).unwrap();
    }
    let rate = yen(&store).unwrap();
    assert_eq!(
        (rate.per_dollar.to_string(), rate.day),
        ("160".into(), date("2026-12-22"))
    );
    assert_eq!(store.dollar_rate("TWD".parse().unwrap()).unwrap(), None);
}

/// Results that were imported with an earlier version of the program stay.
#[test]
fn an_older_database_keeps_its_results() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("old.db");
    let old = rusqlite::Connection::open(&path).unwrap();
    old.pragma_update(None, "foreign_keys", true).unwrap();
    for sql in [
        include_str!("../migrations/0001_filings.sql"),
        include_str!("../migrations/0002_prices.sql"),
        include_str!("../migrations/0003_prices_by_isin.sql"),
        include_str!("../migrations/0004_rescaled_prices.sql"),
        include_str!("../migrations/0005_all_shares.sql"),
        "INSERT INTO company VALUES ('INE0SYNTH010', 'Example', 'EXMPL', 'general');
         INSERT INTO source_file VALUES (7, 'nse_filing', 'a.xml', 'ab', 1, '2026-01-01T00:00:00Z');
         INSERT INTO filing VALUES (3, 7, 'INE0SYNTH010', 'filing', 'consolidated', 'ind_as', 1,
             '2025-01-01', '2025-03-31', '2025-04-25', NULL, 'user', 1);
         INSERT INTO figure VALUES (1, 3, 'revenue', '2025-01-01', '2025-03-31', '5', 'INR', 'T');
         INSERT INTO held_fact VALUES (1, 3, 'net_profit', 'T', 'why');
         INSERT INTO price_history VALUES ('INE0SYNTH010', '2025-01-01', '2025-01-02', NULL);",
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.pragma_update(None, "user_version", 5).unwrap();
    drop(old);

    let store = Store::open(&path).unwrap();
    let company = share(COMPANY);
    let figures = store.figures(&company, Basis::Consolidated, None).unwrap();
    assert_eq!(figures.len(), 1);
    assert_eq!(figures[0].file_name, "a.xml");
    let filings = store.filings(&company).unwrap();
    assert_eq!(filings[0].held.len(), 1);
    // The prices lack the ones of BSE, so they are fetched again.
    assert_eq!(store.price_history(&company).unwrap(), None);
    // What was there before the dashboard came starts on its watchlist.
    assert_eq!(watched(&store), [COMPANY]);
}

fn watched(store: &Store) -> Vec<String> {
    let watchlist = store.watchlist().unwrap().into_iter();
    watchlist.map(|company| company.share.to_string()).collect()
}

#[test]
fn a_company_can_be_put_on_the_watchlist_and_taken_off() {
    let mut store = Store::open_in_memory().unwrap();
    let (one, two) = (
        listing(COMPANY, "ONE", "ONE LTD"),
        listing(OTHER, "TWO", "TWO LTD"),
    );
    store.add_companies(&[one, two]).unwrap();
    assert_eq!(watched(&store), Vec::<String>::new());
    store.watch(&share(OTHER)).unwrap();
    store.watch(&share(OTHER)).unwrap();
    // Nothing is known about this one.
    store.watch(&share("US:AAPL")).unwrap();
    assert_eq!(watched(&store), [OTHER]);

    // Importing results shows an interest in the company.
    let file = filing("a.xml", Q4, "2025-04-25", &[(Metric::Revenue, Q4, "100")]);
    store.save_filing(&file, false).unwrap();
    assert_eq!(watched(&store), [COMPANY, OTHER]);
    store.unwatch(&share(COMPANY)).unwrap();
    assert_eq!(watched(&store), [OTHER]);
    assert_eq!(store.filings(&share(COMPANY)).unwrap().len(), 1);
}

#[test]
fn the_watchlist_follows_a_share_to_its_new_isin() {
    let (old, new) = ("INE002A01018", "INE002A01026");
    let mut store = Store::open_in_memory().unwrap();
    let before = listing(old, "SPLIT", "SPLIT LTD");
    store.add_companies(&[before]).unwrap();
    store.watch(&share(old)).unwrap();
    let after = listing(new, "SPLIT", "SPLIT LTD");
    store
        .save_listings(Market::India, &[after], LISTED.parse().unwrap())
        .unwrap();
    assert_eq!(watched(&store), [new]);
}

fn collected(profit: &str, at: &str) -> CollectedResults {
    let year = "2025-04-01..2026-03-31".parse().unwrap();
    CollectedResults {
        share: share(COMPANY),
        entity_kind: EntityKind::General,
        basis: Basis::Standalone,
        source: SourceRecord {
            kind: SourceKind::Fincrux,
            file_name: "ONE standalone".into(),
            sha256: "ab".repeat(32),
            byte_len: 10,
            fetched_at: at.parse().unwrap(),
        },
        market_value: Some("250000000000".parse().unwrap()),
        figures: vec![Figure {
            metric: Metric::NetProfit,
            period: year,
            value: profit.parse().unwrap(),
            currency: Currency::INR,
            tag: "Net Profit".into(),
        }],
        held: vec![HeldFact {
            metric: Metric::BasicEps,
            tag: "EPS in Rs".into(),
            reason: "it does not fit".into(),
        }],
    }
}

#[test]
fn collected_results_stay_apart_from_filings() {
    let mut store = store_with_company();
    let company = share(COMPANY);
    let filings = store.filings(&company).unwrap().len();
    let figures = store.figures(&company, Basis::Standalone, None).unwrap();
    assert_eq!(store.collected(&company).unwrap(), None);
    let first = collected("2200000000", "2026-12-23T10:00:00Z");
    store.save_collected(&first).unwrap();
    let second = collected("2300000000", "2026-12-24T22:00:00Z");
    store.save_collected(&second).unwrap();

    // The later answer is there, and nothing of the one before.
    let found = store.collected(&company).unwrap().unwrap();
    assert_eq!(found.basis, Basis::Standalone);
    assert_eq!(found.market_value, second.market_value);
    assert_eq!(found.held, second.held);
    assert_eq!(found.figures.len(), 1);
    let stored = &found.figures[0];
    assert_eq!(stored.figure, second.figures[0]);
    assert_eq!(stored.isin_origin, IsinOrigin::Service);
    assert_eq!(stored.filed.origin, DateOrigin::Fetched);
    // In India it was the next day already.
    assert_eq!(stored.filed.date, date("2026-12-25"));
    assert_eq!(stored.file_name, "Fincrux ONE standalone");
    // The filings know nothing of it.
    assert_eq!(store.filings(&company).unwrap().len(), filings);
    let after = store.figures(&company, Basis::Standalone, None).unwrap();
    assert_eq!(after, figures);
}

#[test]
fn questions_and_pauses_of_a_service_are_remembered() {
    let mut store = store_with_company();
    let company = share(COMPANY);
    let [now, later]: [Timestamp; 2] =
        ["2026-12-24T10:00:00Z", "2026-12-25T10:00:00Z"].map(|raw| raw.parse().unwrap());
    assert_eq!(store.asked_at(&company).unwrap(), None);
    store.note_question(&company, now).unwrap();
    store.note_question(&company, later).unwrap();
    assert_eq!(store.asked_at(&company).unwrap(), Some(later));

    let until = |store: &Store, at| store.paused_until(SourceKind::Fincrux, at).unwrap();
    assert_eq!(until(&store, now), None);
    store.pause(SourceKind::Fincrux, later).unwrap();
    assert_eq!(until(&store, now), Some(later));
    assert_eq!(until(&store, later), None);
    store.end_pause(SourceKind::Fincrux).unwrap();
    assert_eq!(until(&store, now), None);
}

#[test]
fn a_second_source_is_compared_later() {
    let mut store = Store::open_in_memory().unwrap();
    let company = share("US:EXMP");
    store
        .add_companies(&[listing("US:EXMP", "EXMP", "EXAMPLE CORP")])
        .unwrap();
    let days = [
        ("2026-12-21", "10"),
        ("2026-12-22", "11"),
        ("2026-12-23", "12"),
    ];
    store
        .save_prices(&company, &prices("2026-12-21", "2026-12-23", &days))
        .unwrap();
    assert_eq!(store.compared_to(&company).unwrap(), None);
    let far = Disputed {
        day: date("2026-12-22"),
        close: "11".parse().unwrap(),
        other_close: "22".parse().unwrap(),
    };
    let closes = [("2026-12-21", "10"), ("2026-12-22", "22")];
    let closes = closes.map(|(day, close)| (date(day), close.parse().unwrap()));
    let closes = BTreeMap::from(closes);
    let range = (date("2026-12-21"), date("2026-12-22"));
    store
        .save_comparison(&company, range, &closes, std::slice::from_ref(&far))
        .unwrap();
    assert_eq!(
        store.compared_to(&company).unwrap(),
        Some(date("2026-12-22"))
    );
    // New prices for the same days leave it as it is.
    store
        .save_prices(&company, &prices("2026-12-21", "2026-12-23", &days))
        .unwrap();
    let history = store.price_history(&company).unwrap().unwrap();
    assert_eq!((history.compared_days, history.disputed), (2, vec![far]));
    // The next comparison finds that the day is right after all.
    store
        .save_comparison(&company, range, &closes, &[])
        .unwrap();
    let history = store.price_history(&company).unwrap().unwrap();
    assert!(history.disputed.is_empty());
}
