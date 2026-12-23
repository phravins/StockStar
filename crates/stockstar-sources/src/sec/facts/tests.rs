use super::*;

const FACTS: &str = include_str!("../../../tests/fixtures/sec_company_facts.json");

fn read_as(text: &str, kind: EntityKind) -> Result<Vec<FilingRecord>, String> {
    let share = ShareId::us("EXMPL").unwrap();
    let owner = Owner {
        share: &share,
        symbol: "EXMPL",
        name: "Example Inc.",
        kind,
    };
    let now = "2026-12-22T10:00:00Z".parse().unwrap();
    read("CIK0000000001.json", text.as_bytes(), &owner, now)
}

fn filings() -> Vec<FilingRecord> {
    read_as(FACTS, EntityKind::General).unwrap()
}

fn value(filing: &FilingRecord, metric: Metric, period: &str) -> Option<String> {
    let period = period.parse().unwrap();
    let figures = filing.figures.iter();
    let mut found = figures.filter(|f| f.metric == metric && f.period == period);
    let one = found.next().map(|f| f.value.to_string());
    assert!(found.next().is_none());
    one
}

const YEAR: &str = "2024-09-29..2025-09-27";

#[test]
fn reads_one_record_for_each_filing_with_results() {
    let filings = filings();
    let about: Vec<_> = filings
        .iter()
        .map(|f| {
            (
                f.accession.as_deref().unwrap(),
                f.period.to_string(),
                f.filed.date.to_string(),
                f.audited,
            )
        })
        .collect();
    let line = |accession, period: &str, filed: &str, audited| {
        (accession, period.to_owned(), filed.to_owned(), audited)
    };
    // The 8-K repeats figures of the yearly report, so it is left out.
    assert_eq!(
        about,
        [
            line(
                "0000000001-25-000010",
                "2025-03-30..2025-06-28",
                "2025-08-01",
                Some(false)
            ),
            line("0000000001-25-000020", YEAR, "2025-10-31", Some(true)),
        ]
    );
    let year = &filings[1];
    assert_eq!(year.standard, AccountingStandard::UsGaap);
    assert_eq!(year.share.as_str(), "US:EXMPL");
    assert_eq!(value(year, Metric::Revenue, YEAR).unwrap(), "420000000000");
    assert_eq!(value(year, Metric::DilutedEps, YEAR).unwrap(), "7.46");
    assert_eq!(
        value(year, Metric::TotalAssets, "2025-09-27").unwrap(),
        "360000000000"
    );
    let eps = year
        .figures
        .iter()
        .find(|f| f.metric == Metric::DilutedEps)
        .unwrap();
    assert_eq!(eps.currency, Currency::USD);
    assert_eq!(eps.tag, "us-gaap:EarningsPerShareDiluted");
}

#[test]
fn the_total_comes_before_a_part_of_it() {
    // Revenue from contracts is a part of all revenues, which count.
    let quarter = &filings()[0];
    let revenue = value(quarter, Metric::Revenue, "2025-03-30..2025-06-28");
    assert_eq!(revenue.unwrap(), "95000000000");
}

#[test]
fn a_month_is_not_a_result() {
    let year = &filings()[1];
    let months = year
        .figures
        .iter()
        .filter(|f| f.metric == Metric::NetProfitOwners);
    assert_eq!(months.count(), 1);
}

#[test]
fn two_values_for_one_period_are_held_back() {
    let quarter = &filings()[0];
    assert_eq!(
        value(quarter, Metric::NetProfitOwners, "2025-03-30..2025-06-28"),
        None
    );
    let held: Vec<_> = quarter
        .held
        .iter()
        .map(|h| (h.metric, h.reason.as_str()))
        .collect();
    assert_eq!(
        held,
        [(
            Metric::NetProfitOwners,
            "the filing gives 23000000000 and 23400000000 for 2025-03-30..2025-06-28"
        )]
    );
}

#[test]
fn a_balance_sheet_that_does_not_balance_is_held_back() {
    let text = FACTS.replacen("360000000000, \"accn\"", "360000000001, \"accn\"", 1);
    assert_ne!(text, FACTS);
    let year = &read_as(&text, EntityKind::General).unwrap()[1];
    assert_eq!(value(year, Metric::TotalAssets, "2025-09-27"), None);
    assert_eq!(year.held.len(), 2);
    assert!(year.held[0].reason.contains("differ"));
}

/// As for companies from other countries, which repeat a year in dollars.
#[test]
fn the_currency_of_the_books_counts() {
    let fact = |value: &str| {
        format!(
            r#"[{{"start":"2024-01-01","end":"2024-12-31","val":{value},"accn":"1-25-1","form":"20-F","filed":"2025-04-17"}}]"#
        )
    };
    let text = format!(
        r#"{{"facts":{{"ifrs-full":{{
            "Revenue":{{"units":{{"TWD":{},"USD":{}}}}},
            "ProfitLoss":{{"units":{{"TWD":{}}}}},
            "DilutedEarningsLossPerShare":{{"units":{{"TWD/shares":{}}}}}
        }}}}}}"#,
        fact("2.8943077E12"),
        fact("88268000000"),
        fact("1157523900000"),
        fact("44.68"),
    );
    let filings = read_as(&text, EntityKind::General).unwrap();
    assert_eq!(filings.len(), 1);
    assert_eq!(filings[0].standard, AccountingStandard::Ifrs);
    let revenue = &filings[0].figures[0];
    assert_eq!(
        (revenue.value.to_string(), revenue.currency.as_str()),
        ("2894307700000".into(), "TWD")
    );
    assert_eq!(filings[0].figures.len(), 3);
    assert_eq!(filings[0].audited, Some(true));
}

#[test]
fn broken_files_are_refused() {
    for text in ["", "3", r#"{"facts":{"us-gaap":{"Assets":{"units":3}}}}"#] {
        assert!(read_as(text, EntityKind::General).is_err(), "{text}");
    }
    let empty = r#"{"facts":{"dei":{"X":{"units":{}}}}}"#;
    assert!(read_as(empty, EntityKind::General).unwrap().is_empty());
    let wrong_day = FACTS.replace("\"2025-10-31\"", "\"2025-13-31\"");
    assert!(read_as(&wrong_day, EntityKind::General).is_err());
}

#[test]
fn interest_costs_a_bank_its_business() {
    let metric = |kind| {
        let filings = read_as(FACTS, kind).unwrap();
        let figures = filings[1].figures.iter();
        let mut interest = figures.filter(|f| f.tag == "us-gaap:InterestExpense");
        interest.next().unwrap().metric
    };
    assert_eq!(metric(EntityKind::Bank), Metric::InterestExpended);
    assert_eq!(metric(EntityKind::General), Metric::FinanceCosts);
}
