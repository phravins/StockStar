//! The made-up company as a data service would give it: without total assets,
//! audits and filing days, and with the profit of the whole group.

use super::*;

fn collected() -> Case {
    use Metric::*;
    let mut case = Case::company();
    for metric in [
        NetProfitOwners,
        TotalEquity,
        TotalLiabilities,
        TotalAssets,
        BorrowingsNonCurrent,
        BorrowingsCurrent,
        FaceValue,
    ] {
        case.drop_all(metric);
    }
    for (year, profit) in YEARS.iter().zip(["480", "420", "315", "262", "210"]) {
        case.set(NetProfit, year, profit);
    }
    case.set(NetProfit, LAST_QUARTER, "125");
    // The part of the owners in the latest year only.
    case.set(NetProfitOwners, LATEST, "460");
    case.set(Borrowings, YEAR_END, "690");
    case.set_rupees(SharesOutstanding, QUARTER_END, "1000000000");
    for stored in &mut case.figures {
        stored.isin_origin = IsinOrigin::Service;
        stored.standard = AccountingStandard::Unstated;
        stored.filed.date = date("2026-12-22");
        stored.filed.origin = DateOrigin::Fetched;
        stored.audited = None;
    }
    case.service = Some(Service {
        name: "Some Service",
        market_value: Some("110000000000".parse().unwrap()),
        asked_on: date("2026-12-22"),
    });
    case
}

#[test]
fn a_rating_from_a_data_service_says_so() {
    use Measure::*;
    let case = collected();
    let assessment = case.assess();
    let scores = assessment.factors.iter().flat_map(|f| &f.scores);
    let found: Vec<_> = scores.map(|s| (s.measure, value(s))).collect();
    let of = |measure| {
        let found = found.iter().find(|(other, _)| *other == measure);
        found.unwrap().1.as_str()
    };
    // From 210 to 480 in four years, both for the whole group.
    assert_eq!(of(ProfitGrowth), "22.96");
    // The rest is the same as from the filings.
    assert_eq!(of(ReturnOnEquity), "20");
    assert_eq!(of(PriceToEarnings), "23.91");
    assert_eq!(of(PriceToBook), "4.78");
    assert_eq!(of(DebtToEquity), "0.3");
    assert_eq!(assessment.measures(), (11, 11));
    assert_eq!(case.stars(), 4);
    let (state, detail) = case.check(CheckKind::Source);
    assert_eq!(state, CheckState::Flagged);
    assert!(detail.contains("Some Service, not from the official filings"));
    for kind in [
        CheckKind::Identity,
        CheckKind::BalanceSheet,
        CheckKind::Shares,
    ] {
        assert_eq!(case.check(kind).0, CheckState::Passed, "{kind:?}");
    }
    // Filings need no such remark.
    let filed = Case::company().assess();
    assert!(!filed.checks.iter().any(|c| c.kind == CheckKind::Source));
}

#[test]
fn return_on_equity_is_left_out_when_the_shares_changed() {
    let mut case = collected();
    case.drop_all(Metric::NetProfitOwners);
    let assessment = case.assess();
    assert_eq!(assessment.left_out[0].measure, Measure::ReturnOnEquity);
    assert!(
        assessment.left_out[0]
            .because
            .contains("part of the owners")
    );
    assert!(matches!(assessment.verdict, Verdict::Rated { .. }));
    // The price needs the earnings per share, and without them no stars.
    case.drop_all(Metric::BasicEps);
    assert_eq!(
        case.refusal(),
        "Year to 31 Mar 2026: Basic EPS is not stored"
    );
}

#[test]
fn the_market_value_has_to_fit_the_stored_price() {
    let mut case = collected();
    let mut service = case.service.unwrap();
    service.market_value = Some("55000000000".parse().unwrap());
    case.service = Some(service);
    assert!(case.refusal().contains("gives a price of 55 a share"));
    service.market_value = None;
    case.service = Some(service);
    assert!(case.refusal().contains("cannot be checked"));
    // A bonus after the day on which the results were fetched.
    let mut case = collected();
    case.rescaled_on = Some(date("2026-12-23"));
    assert!(case.refusal().contains("before that"));
}

#[test]
fn a_loss_of_the_owners_alone_also_caps_the_stars() {
    let mut case = collected();
    case.set_rupees(Metric::BasicEps, LATEST, "-0.2");
    let Verdict::Rated { stars, .. } = case.assess().verdict else {
        panic!("not rated");
    };
    assert!(stars <= 2);
}

#[test]
fn lenders_need_the_official_results() {
    let mut case = collected();
    case.kind = EntityKind::Nbfc;
    assert!(
        case.refusal()
            .contains("total assets that Some Service gives")
    );
}
