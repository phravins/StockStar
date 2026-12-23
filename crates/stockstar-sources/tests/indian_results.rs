#![allow(clippy::unwrap_used)]

use jiff::{Timestamp, civil::Date};
use proptest::prelude::*;
use stockstar_core::{AccountingStandard, Basis, DateOrigin, EntityKind, IsinOrigin, Metric};
use stockstar_sources::{
    LocalFile,
    india::{ImportError, ResultsFile, ResultsForm},
};

const COMPANY: &str = include_str!("fixtures/ind_as_consolidated_q4.xml");
const BANK: &str = include_str!("fixtures/bank_standalone_q1.xml");
const COMPANY_FILE: &str = "INTEGRATED_FILING_INDAS_1_25042025183000_WEB.xml";

fn file(name: &str, text: &str) -> LocalFile {
    LocalFile::from_bytes(name.to_owned(), text.as_bytes().to_vec())
}

fn parse(text: &str) -> Result<ResultsFile, ImportError> {
    ResultsFile::parse(&file(COMPANY_FILE, text), None)
}

fn value(results: &ResultsFile, metric: Metric, period: &str) -> Option<String> {
    let wanted = period.parse().unwrap();
    let found = results
        .figures
        .iter()
        .find(|f| f.metric == metric && f.period == wanted);
    found.map(|f| f.value.to_string())
}

fn date(raw: &str) -> Date {
    raw.parse().unwrap()
}

fn now() -> Timestamp {
    "2026-12-22T10:00:00Z".parse().unwrap()
}

#[test]
fn reads_a_company_filing() {
    let results = parse(COMPANY).unwrap();
    assert_eq!(results.form, ResultsForm::IndAs);
    assert_eq!(results.basis, Basis::Consolidated);
    assert_eq!(results.audited, Some(true));
    assert_eq!(results.company_name, "Example Industries & Sons Limited");
    assert_eq!(results.symbol.as_deref(), Some("EXAMPLEIND"));
    assert_eq!(results.period.to_string(), "2025-01-01..2025-03-31");
    assert_eq!(results.warnings, [""; 0]);
    assert_eq!(results.held, []);

    let quarter = "2025-01-01..2025-03-31";
    let year = "2024-04-01..2025-03-31";
    // Full rupees as filed, although the statement is rounded to crores.
    assert_eq!(
        value(&results, Metric::Revenue, quarter).as_deref(),
        Some("12340000000")
    );
    assert_eq!(
        value(&results, Metric::Revenue, year).as_deref(),
        Some("45670000000")
    );
    assert_eq!(
        value(&results, Metric::NetProfit, year).as_deref(),
        Some("4180000000")
    );
    assert_eq!(
        value(&results, Metric::BasicEps, year).as_deref(),
        Some("41.8")
    );
    assert_eq!(
        value(&results, Metric::TotalAssets, "2025-03-31").as_deref(),
        Some("60000000000")
    );
    assert_eq!(
        value(&results, Metric::FaceValue, "2025-03-31").as_deref(),
        Some("10")
    );
    // Marked nil in the file, so it is missing and not zero.
    assert_eq!(value(&results, Metric::FinanceCosts, quarter), None);

    let unmapped: Vec<_> = results.unmapped.iter().map(|u| u.tag.as_str()).collect();
    assert_eq!(unmapped, ["DebtEquityRatio"]);
}

#[test]
fn reads_a_bank_filing_with_a_loss() {
    let results = ResultsFile::parse(&file("bank.xml", BANK), None).unwrap();
    assert_eq!(results.form, ResultsForm::Banking);
    assert_eq!(results.basis, Basis::Standalone);
    assert_eq!(results.audited, Some(false));
    assert_eq!(
        value(&results, Metric::NetProfit, "2024-04-01..2024-06-30").as_deref(),
        Some("-250500000")
    );
    // The quarter and the year to date are the same period in a first quarter.
    assert_eq!(results.figures.len(), 2);

    let file = file("bank.xml", BANK);
    let isin = Some(("INE0TESTB012".parse().unwrap(), IsinOrigin::User));
    let record = results
        .into_record(&file, isin, Some(date("2024-07-20")), now())
        .unwrap();
    assert_eq!(record.entity_kind, EntityKind::Bank);
    assert_eq!(record.standard, AccountingStandard::IndianGaap);
    assert_eq!(record.isin_origin, IsinOrigin::User);
    assert_eq!(record.filed.origin, DateOrigin::User);
}

/// What only banks state: reserves in place of one equity figure, and bad loans
/// that are dated with the whole period although they are a position at its end.
#[test]
fn reads_the_balance_sheet_of_a_bank() {
    let extra = r#"
  <context id="OneI">
    <entity><identifier scheme="http://www.example.com">999002</identifier></entity>
    <period><instant>2024-06-30</instant></period>
  </context>
  <in-bse-fin:CapitalAndLiabilities contextRef="OneI" unitRef="INR">900</in-bse-fin:CapitalAndLiabilities>
  <in-bse-fin:ReservesAndSurplus contextRef="OneI" unitRef="INR">80</in-bse-fin:ReservesAndSurplus>
  <in-bse-fin:GrossNonPerformingAssets contextRef="OneD" unitRef="INR">12</in-bse-fin:GrossNonPerformingAssets>
  <in-bse-fin:NonPerformingAssets contextRef="OneD" unitRef="INR">5</in-bse-fin:NonPerformingAssets>
  <in-bse-fin:NonPerformingAssets contextRef="FourD" unitRef="INR">5</in-bse-fin:NonPerformingAssets>
</xbrl>"#;
    let text = BANK.replace("</xbrl>", extra);
    let results = ResultsFile::parse(&file("bank.xml", &text), None).unwrap();
    assert_eq!(results.held, []);
    let expected = [
        (Metric::EquityAndLiabilities, "900"),
        (Metric::ReservesAndSurplus, "80"),
        (Metric::GrossBadLoans, "12"),
        (Metric::NetBadLoans, "5"),
    ];
    for (metric, amount) in expected {
        let found = value(&results, metric, "2024-06-30");
        assert_eq!(found.as_deref(), Some(amount), "{metric}");
    }
}

#[test]
fn conflicting_values_are_held() {
    let text = COMPANY.replace(
        "</xbrli:xbrl>",
        r#"<in-capmkt:Assets contextRef="OneI" unitRef="INR">1</in-capmkt:Assets>
           <in-capmkt:Assets contextRef="OneI" unitRef="INR">60000000000</in-capmkt:Assets>
           </xbrli:xbrl>"#,
    );
    let results = parse(&text).unwrap();
    assert_eq!(value(&results, Metric::TotalAssets, "2025-03-31"), None);
    assert_eq!(results.held.len(), 2);
    assert!(
        results.held[0]
            .reason
            .contains("gives both 60000000000 and 1")
    );
}

#[test]
fn unusable_figures_are_held_with_a_reason() {
    let cases = [
        // (what to change, replacement, expected reason)
        (
            r#"contextRef="OneI" unitRef="INR" decimals="-7">60"#,
            r#"contextRef="OneD" unitRef="INR">60"#,
            "instead of one date",
        ),
        (
            r#"contextRef="OneI" unitRef="INR" decimals="-7">60"#,
            r#"contextRef="gone" unitRef="INR">60"#,
            "dates are missing",
        ),
        (
            r#"contextRef="OneI" unitRef="INR" decimals="-7">60"#,
            r#"contextRef="OneI" unitRef="pure">60"#,
            "unit does not fit",
        ),
        (
            r#"contextRef="OneI" unitRef="INR" decimals="-7">60"#,
            r#"contextRef="OneI">60"#,
            "no unit",
        ),
        (">60000000000<", ">60,000<", "not a plain number"),
        (">60000000000<", ">6e10<", "not a plain number"),
    ];
    for (from, to, reason) in cases {
        let changed = COMPANY.replace(from, to);
        assert_ne!(changed, COMPANY, "{from}");
        let results = parse(&changed).unwrap();
        assert_eq!(
            value(&results, Metric::TotalAssets, "2025-03-31"),
            None,
            "{to}"
        );
        assert_eq!(results.held.len(), 1, "{to}");
        assert!(
            results.held[0].reason.contains(reason),
            "{}",
            results.held[0].reason
        );
    }
}

#[test]
fn basis_must_be_clear() {
    let missing = COMPANY.replace(">Consolidated<", "><");
    assert_eq!(parse(&missing).unwrap_err(), ImportError::BasisMissing);
    let both = COMPANY.replace(
        "</xbrli:xbrl>",
        r#"<in-capmkt:NatureOfReportStandaloneConsolidated contextRef="FourD">Standalone</in-capmkt:NatureOfReportStandaloneConsolidated></xbrli:xbrl>"#,
    );
    assert!(matches!(
        parse(&both),
        Err(ImportError::Contradiction { what: "basis", .. })
    ));
}

#[test]
fn layout_must_be_clear() {
    // A bank's tags in a file named as an ordinary company.
    let named_wrong = file(COMPANY_FILE, BANK);
    assert!(matches!(
        ResultsFile::parse(&named_wrong, None),
        Err(ImportError::FormUnclear(_))
    ));
    assert!(ResultsFile::parse(&named_wrong, Some(ResultsForm::Banking)).is_ok());

    let nbfc = file(
        "INTEGRATED_FILING_NBFC_INDAS_1_25042025183000_WEB.xml",
        COMPANY,
    );
    assert_eq!(
        ResultsFile::parse(&nbfc, None).unwrap().form,
        ResultsForm::NbfcIndAs
    );

    // Nothing in the name rules out an NBFC, so the user is told.
    let unnamed = COMPANY.replace("example-IndAS-entry-point.xsd", "example.xsd");
    let results = ResultsFile::parse(&file("download.xml", &unnamed), None).unwrap();
    assert!(results.warnings[0].contains("--form nbfc"));

    let insurer = COMPANY.replace("ProfitLossForPeriod", "ProfitLossAfterTax");
    assert_eq!(parse(&insurer).unwrap_err(), ImportError::Insurer);
}

#[test]
fn other_taxonomies_are_refused() {
    let other = COMPANY.replace("/in-capmkt\"", "/in-bse-shp\"");
    let error = parse(&other).unwrap_err();
    assert!(error.to_string().contains("in-bse-shp"), "{error}");
}

#[test]
fn identity_and_dates_are_checked() {
    let source = file(COMPANY_FILE, COMPANY);
    let results = parse(COMPANY).unwrap();
    let record = |isin: Option<&str>, filed: Option<&str>| {
        let isin = isin.map(|i| (i.parse().unwrap(), IsinOrigin::User));
        results
            .clone()
            .into_record(&source, isin, filed.map(date), now())
    };

    let good = record(None, None).unwrap();
    assert_eq!(good.share.as_str(), "INE0SYNTH010");
    assert_eq!(good.isin_origin, IsinOrigin::Filing);
    assert_eq!(good.filed.date, date("2025-04-25"));
    assert_eq!(good.filed.origin, DateOrigin::FileName);
    assert_eq!(good.source.byte_len, COMPANY.len() as u64);

    assert!(matches!(
        record(Some("INE0OTHER012"), None),
        Err(ImportError::IsinMismatch { .. })
    ));
    assert!(matches!(
        record(None, Some("2025-03-31")),
        Err(ImportError::FiledTooEarly { .. })
    ));
    assert!(matches!(
        record(None, Some("2027-01-01")),
        Err(ImportError::FiledInFuture(_))
    ));

    let unnamed = COMPANY.replace(">INE0SYNTH010<", "><");
    let source = file("INDAS.xml", &unnamed);
    let results = ResultsFile::parse(&source, None).unwrap();
    let no_isin = results.clone().into_record(&source, None, None, now());
    assert_eq!(no_isin.unwrap_err(), ImportError::IsinMissing);
    let given = Some(("INE0SYNTH010".parse().unwrap(), IsinOrigin::User));
    let no_date = results.into_record(&source, given, None, now());
    assert_eq!(no_date.unwrap_err(), ImportError::FilingDateMissing);
}

#[test]
fn disagreeing_period_dates_are_reported() {
    let text = COMPANY.replace(
        r#"DateOfEndOfReportingPeriod contextRef="OneD">2025-03-31"#,
        r#"DateOfEndOfReportingPeriod contextRef="OneD">2025-06-30"#,
    );
    assert!(parse(&text).unwrap().warnings[0].contains("2025-06-30"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2000)) {
        let _ = ResultsFile::parse(&LocalFile::from_bytes("a.xml".into(), bytes), None);
    }

    /// Damages a valid file in several places. It must either be refused or
    /// give text that is safe to draw.
    #[test]
    fn damaged_files_never_panic(
        edits in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>(), 0..3_u8), 1..12),
        bank in any::<bool>(),
    ) {
        let mut bytes = if bank { BANK } else { COMPANY }.as_bytes().to_vec();
        for (index, byte, action) in edits {
            let at = index.index(bytes.len());
            match action {
                0 => bytes[at] = byte,
                1 => { bytes.remove(at); }
                _ => bytes.insert(at, byte),
            }
        }
        if let Ok(results) = ResultsFile::parse(&LocalFile::from_bytes("a.xml".into(), bytes), None) {
            prop_assert!(!results.company_name.chars().any(char::is_control));
            prop_assert!(results.unmapped.iter().all(|u| !u.value.chars().any(char::is_control)));
        }
    }
}
