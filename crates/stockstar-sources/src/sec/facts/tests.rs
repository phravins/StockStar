use stockstar_core::Currency;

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
fn the_cover_page_counts_the_shares() {
    let filings = filings();
    let year = &filings[1];
    assert_eq!(year.form.as_deref(), Some("10-K"));
    let shares = value(year, Metric::SharesOutstanding, "2025-10-17");
    assert_eq!(shares.unwrap(), "15000000000");
    let figures = year.figures.iter();
    let mut counts = figures.filter(|f| f.metric == Metric::SharesOutstanding);
    assert_eq!(counts.next().unwrap().currency, Currency::NONE);
}

/// Values of one day in a yearly report, each with its set of tags and unit.
fn day_report(values: &[(&str, &str, &str, &str)]) -> FilingRecord {
    let mut sets: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (set, tag, unit, value) in values {
        let fact = format!(
            r#""{tag}":{{"units":{{"{unit}":[{{"end":"2024-12-31","val":{value},"accn":"1-25-1","form":"20-F/A","filed":"2025-02-20"}}]}}}}"#
        );
        sets.entry(set).or_default().push(fact);
    }
    let year = r#""NetIncomeLoss":{"units":{"USD":[{"start":"2024-01-01","end":"2024-12-31","val":5,"accn":"1-25-1","form":"20-F/A","filed":"2025-02-20"}]}}"#;
    sets.entry("us-gaap").or_default().push(year.into());
    let sets: Vec<String> = sets
        .iter()
        .map(|(set, facts)| format!(r#""{set}":{{{}}}"#, facts.join(",")))
        .collect();
    let text = format!(r#"{{"facts":{{{}}}}}"#, sets.join(","));
    read_as(&text, EntityKind::General).unwrap().remove(0)
}

const DAY: &str = "2024-12-31";

#[test]
fn two_counts_of_the_shares_have_to_agree() {
    let count = |cover: &str, sheet: &str| {
        let filing = day_report(&[
            ("dei", "EntityCommonStockSharesOutstanding", "shares", cover),
            ("us-gaap", "CommonStockSharesOutstanding", "shares", sheet),
        ]);
        assert_eq!(filing.form.as_deref(), Some("20-F/A"));
        value(&filing, Metric::SharesOutstanding, DAY)
    };
    assert_eq!(count("1234567", "1234567").unwrap(), "1234567");
    // The balance sheet counts thousands.
    assert_eq!(count("1234567", "1235000").unwrap(), "1234567");
    // One of the two is ten times too small.
    assert_eq!(count("1234567", "12345670"), None);
}

#[test]
fn all_debt_is_one_figure_with_its_tags() {
    let filing = day_report(&[
        ("us-gaap", "LongTermDebtNoncurrent", "USD", "80"),
        ("us-gaap", "LongTermDebtCurrent", "USD", "12"),
        ("us-gaap", "CommercialPaper", "USD", "8"),
        ("us-gaap", "LongTermDebt", "USD", "92"),
    ]);
    assert_eq!(value(&filing, Metric::Borrowings, DAY).unwrap(), "100");
    let debt = filing
        .figures
        .iter()
        .find(|f| f.metric == Metric::Borrowings);
    assert_eq!(
        debt.unwrap().tag,
        "us-gaap:LongTermDebtNoncurrent + LongTermDebtCurrent + CommercialPaper"
    );
    // What is due within a year is unknown, and never zero.
    let filing = day_report(&[("us-gaap", "LongTermDebtNoncurrent", "USD", "80")]);
    assert_eq!(value(&filing, Metric::Borrowings, DAY), None);
}

#[test]
fn the_owners_part_is_the_total_without_the_minority() {
    let total = "StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest";
    let filing = day_report(&[
        ("us-gaap", total, "USD", "500"),
        ("us-gaap", "MinorityInterest", "USD", "40"),
    ]);
    assert_eq!(value(&filing, Metric::EquityOwners, DAY).unwrap(), "460");
    let owners = filing
        .figures
        .iter()
        .find(|f| f.metric == Metric::EquityOwners);
    let tag = &owners.unwrap().tag;
    assert!(tag.ends_with(" - MinorityInterest"), "{tag}");
    // Without the minority's part the owners' part is unknown.
    let filing = day_report(&[("us-gaap", total, "USD", "500")]);
    assert_eq!(value(&filing, Metric::EquityOwners, DAY), None);
    // What the company states itself comes first.
    let filing = day_report(&[
        ("us-gaap", total, "USD", "500"),
        ("us-gaap", "MinorityInterest", "USD", "40"),
        ("us-gaap", "StockholdersEquity", "USD", "455"),
    ]);
    assert_eq!(value(&filing, Metric::EquityOwners, DAY).unwrap(), "455");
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

/// A yearly report with these values of the year 2024 and of its last day.
fn report(standard: &str, unit: &str, values: &[(&str, i64)]) -> FilingRecord {
    let tags = values.iter().map(|(tag, value)| {
        let start = match *tag {
            "Assets" | "LiabilitiesAndStockholdersEquity" => "",
            _ => r#""start":"2024-01-01","#,
        };
        format!(
            r#""{tag}":{{"units":{{"{unit}":[{{{start}"end":"2024-12-31","val":{value},"accn":"0000000001-25-000001","form":"10-K","filed":"2025-02-20"}}]}}}}"#
        )
    });
    let tags: Vec<String> = tags.collect();
    let text = format!(r#"{{"facts":{{"{standard}":{{{}}}}}}}"#, tags.join(","));
    read_as(&text, EntityKind::General).unwrap().remove(0)
}

const WHOLE_YEAR: &str = "2024-01-01..2024-12-31";

/// As in the yearly report of a large company for 2014, which gave its sales in
/// the United States as the total.
#[test]
fn a_total_that_is_less_than_a_part_is_held_back() {
    let values = [
        ("Revenues", 28_400),
        ("SalesRevenueNet", 82_006),
        ("NetIncomeLoss", 5),
    ];
    let filing = report("us-gaap", "USD", &values);
    assert_eq!(value(&filing, Metric::Revenue, WHOLE_YEAR), None);
    let reason = &filing.held[0].reason;
    assert!(
        reason.contains("28400") && reason.contains("82006"),
        "{reason}"
    );

    // Insurers can tag their other revenue as the total.
    let values = [
        ("Revenue", 8_129),
        ("InsuranceRevenue", 28_888),
        ("ProfitLoss", 5),
    ];
    let filing = report("ifrs-full", "CAD", &values);
    assert_eq!(value(&filing, Metric::Revenue, WHOLE_YEAR), None);
    assert_eq!(filing.held.len(), 1);

    // The part alone is not shown as the total.
    let filing = report("ifrs-full", "CAD", &[values[1], values[2]]);
    assert_eq!(value(&filing, Metric::Revenue, WHOLE_YEAR), None);
    assert_eq!(filing.held, []);
}

#[test]
fn losses_and_taxes_do_not_make_a_total_wrong() {
    // The total of an oil company that lost on its shares in others.
    let contracts = "RevenueFromContractWithCustomerExcludingAssessedTax";
    let filing = report(
        "us-gaap",
        "USD",
        &[("Revenues", 44_995), (contracts, 45_631)],
    );
    assert_eq!(
        value(&filing, Metric::Revenue, WHOLE_YEAR).unwrap(),
        "44995"
    );
    // Sales of tobacco with and without the tax on it.
    let with_tax = "RevenueFromContractWithCustomerIncludingAssessedTax";
    let filing = report(
        "us-gaap",
        "USD",
        &[("Revenues", 37_878), (with_tax, 93_000)],
    );
    assert_eq!(
        value(&filing, Metric::Revenue, WHOLE_YEAR).unwrap(),
        "37878"
    );
}

#[test]
fn total_assets_count_only_with_their_balance_sheet() {
    let year = &filings()[1];
    let sums = |metric| {
        let figures = year.figures.iter().filter(move |f| f.metric == metric);
        figures.map(|f| f.period).collect::<Vec<_>>()
    };
    assert_eq!(
        sums(Metric::TotalAssets),
        sums(Metric::EquityAndLiabilities)
    );
    // Some companies never tag the other side.
    let filing = report("us-gaap", "USD", &[("Assets", 100), ("NetIncomeLoss", 5)]);
    assert_eq!(
        value(&filing, Metric::TotalAssets, "2024-12-31").unwrap(),
        "100"
    );
}
