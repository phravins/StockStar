//! One made-up company, changed a little in each test.

mod collected;
mod united_states;

use jiff::{
    ToSpan,
    civil::{Date, Weekday},
};
use rust_decimal::Decimal;

use super::*;
use crate::{
    AccountingStandard, Basis, Currency, DailyBar, DateOrigin, EntityKind, Figure, FilingDate,
    IsinOrigin, Metric,
};

const LATEST: &str = "2025-04-01..2026-03-31";
const PREVIOUS: &str = "2024-04-01..2025-03-31";
const YEARS: [&str; 5] = [
    LATEST,
    PREVIOUS,
    "2023-04-01..2024-03-31",
    "2022-04-01..2023-03-31",
    "2021-04-01..2022-03-31",
];
const YEAR_END: &str = "2026-03-31";
const LAST_QUARTER: &str = "2026-07-01..2026-09-30";
const QUARTER_END: &str = "2026-09-30";

fn date(raw: &str) -> Date {
    raw.parse().unwrap()
}

struct Case {
    kind: EntityKind,
    basis: Basis,
    figures: Vec<StoredFigure>,
    prices: Vec<DailyBar>,
    prices_to: Option<Date>,
    rescaled_on: Option<Date>,
    today: Date,
    service: Option<Service>,
}

impl Case {
    /// A growing company with some debt. Amounts are in crore.
    pub(super) fn company() -> Self {
        use Metric::*;
        let mut case = Self {
            kind: EntityKind::General,
            basis: Basis::Consolidated,
            figures: Vec::new(),
            prices: market(&[
                ("2021-12-23", "100"),
                ("2023-06-01", "85"),
                ("2023-06-02", "70"),
                ("2024-06-03", "85"),
                ("2024-06-04", "100"),
                ("2026-01-05", "110"),
            ]),
            prices_to: Some(date("2026-12-22")),
            rescaled_on: None,
            today: date("2026-12-23"),
            service: None,
        };
        for (year, profit) in YEARS.iter().zip(["460", "400", "300", "250", "200"]) {
            case.set(NetProfitOwners, year, profit);
        }
        for (year, cash) in YEARS.iter().zip(["506", "440", "330", "275", "220"]) {
            case.set(CashFromOperations, year, cash);
        }
        case.set(Revenue, LATEST, "4600");
        case.set(Revenue, PREVIOUS, "4000");
        for (metric, value) in [
            (EquityOwners, "2300"),
            (TotalEquity, "2400"),
            (TotalLiabilities, "3600"),
            (TotalAssets, "6000"),
            (BorrowingsNonCurrent, "460"),
            (BorrowingsCurrent, "230"),
            (PaidUpEquity, "1000"),
        ] {
            case.set(metric, YEAR_END, value);
        }
        case.set(PaidUpEquity, QUARTER_END, "1000");
        case.set(NetProfitOwners, LAST_QUARTER, "120");
        for (metric, period, value) in [
            (FaceValue, YEAR_END, "10"),
            (FaceValue, QUARTER_END, "10"),
            (BasicEps, LATEST, "4.6"),
        ] {
            case.set_rupees(metric, period, value);
        }
        case
    }

    /// The same numbers for a bank, which states other things.
    fn bank() -> Self {
        use Metric::*;
        let mut case = Self::company();
        case.kind = EntityKind::Bank;
        for metric in [
            Revenue,
            EquityOwners,
            TotalEquity,
            TotalLiabilities,
            BorrowingsNonCurrent,
            BorrowingsCurrent,
        ] {
            case.drop_all(metric);
        }
        case.set(InterestEarned, LATEST, "4600");
        case.set(InterestEarned, PREVIOUS, "4000");
        for (metric, value) in [
            (ReservesAndSurplus, "1300"),
            (EquityAndLiabilities, "60000"),
            (TotalAssets, "60000"),
            (Advances, "40000"),
            (GrossBadLoans, "800"),
            (NetBadLoans, "320"),
        ] {
            case.set(metric, YEAR_END, value);
        }
        case
    }

    fn set(&mut self, metric: Metric, period: &str, crore: &str) {
        let rupees = crore.parse::<Decimal>().unwrap() * Decimal::from(10_000_000);
        self.set_rupees(metric, period, &rupees.to_string());
    }

    fn set_rupees(&mut self, metric: Metric, period: &str, value: &str) {
        let period: Period = period.parse().unwrap();
        self.drop(metric, &period.to_string());
        let filed = period.end().saturating_add(40.days());
        self.figures.push(StoredFigure {
            figure: Figure {
                metric,
                period,
                value: value.parse().unwrap(),
                currency: Currency::INR,
                tag: "SomeTag".into(),
            },
            before: None,
            standard: AccountingStandard::IndAs,
            audited: Some(true),
            filed: FilingDate {
                date: filed,
                time: None,
                origin: DateOrigin::FileName,
            },
            isin_origin: IsinOrigin::Filing,
            version: 1,
            file_name: format!("{}.xml", period.end()),
            sha256: String::new(),
            fetched_at: "2026-12-22T10:00:00Z".parse().unwrap(),
        });
    }

    fn drop(&mut self, metric: Metric, period: &str) {
        let period: Period = period.parse().unwrap();
        self.figures
            .retain(|f| f.figure.metric != metric || f.figure.period != period);
    }

    fn drop_all(&mut self, metric: Metric) {
        self.figures.retain(|f| f.figure.metric != metric);
    }

    fn assess(&self) -> Assessment {
        assess(&Evidence {
            kind: self.kind,
            basis: self.basis,
            figures: &self.figures,
            prices: &self.prices,
            prices_to: self.prices_to,
            rescaled_on: self.rescaled_on,
            today: self.today,
            us: None,
            service: self.service,
        })
    }

    fn stars(&self) -> u8 {
        match self.assess().verdict {
            Verdict::Rated { stars, .. } => stars,
            Verdict::NotRated { reasons } => panic!("not rated: {reasons:?}"),
        }
    }

    /// The only reason why there is no rating.
    fn refusal(&self) -> String {
        match self.assess().verdict {
            Verdict::NotRated { reasons } if reasons.len() == 1 => reasons[0].clone(),
            other => panic!("{other:?}"),
        }
    }

    fn score(&self, measure: Measure) -> Score {
        let scores = self.assess().factors.into_iter().flat_map(|f| f.scores);
        scores.into_iter().find(|s| s.measure == measure).unwrap()
    }

    fn check(&self, kind: CheckKind) -> (CheckState, String) {
        let checks = self.assess().checks.into_iter();
        let check = checks.into_iter().find(|c| c.kind == kind).unwrap();
        (check.state, check.detail)
    }
}

/// Prices on every weekday up to 22 December 2026. Each one holds from the
/// given day on.
fn market(changes: &[(&str, &str)]) -> Vec<DailyBar> {
    let last = date("2026-12-22");
    let days = date(changes[0].0).series(1.day());
    let days = days.take_while(|day| *day <= last);
    let open = |day: &Date| !matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday);
    days.filter(open)
        .map(|day| {
            let price = changes.iter().rfind(|(from, _)| date(from) <= day).unwrap();
            let price = price.1.parse().unwrap();
            DailyBar {
                day,
                open: price,
                high: price,
                low: price,
                close: price,
                volume: 1,
            }
        })
        .collect()
}

fn value(score: &Score) -> String {
    match score.reading {
        Reading::Value(value) => value.round_dp(2).normalize().to_string(),
        Reading::Settled { because, .. } => because.to_owned(),
    }
}

/// Worked out by hand from the figures in `Case::company`.
#[test]
fn a_company_is_rated_from_its_figures() {
    use Measure::*;
    let assessment = Case::company().assess();
    let expected = [
        (RevenueGrowth, "15", 5),
        // From 200 to 460 in four years.
        (ProfitGrowth, "23.15", 5),
        (ReturnOnEquity, "20", 5),
        (CashBehindProfit, "110", 4),
        (LossYears, "0", 5),
        (DebtToEquity, "0.3", 4),
        (LargestFall, "30", 4),
        (PriceToEarnings, "23.91", 3),
        (PriceToBook, "4.78", 2),
        (AboveAverage, "0", 3),
        (YearReturn, "10", 4),
    ];
    let scores = assessment.factors.iter().flat_map(|f| &f.scores);
    let found: Vec<_> = scores.map(|s| (s.measure, value(s), s.points)).collect();
    assert_eq!(found.len(), expected.len());
    for (found, expected) in found.iter().zip(expected) {
        assert_eq!((found.0, found.1.as_str(), found.2), expected);
    }
    // 35% of 19/4, 25% of 13/3, 20% of 5/2 and 20% of 7/2.
    let Verdict::Rated {
        stars,
        points,
        capped,
    } = assessment.verdict
    else {
        panic!("{:?}", assessment.verdict);
    };
    assert_eq!(
        (stars, points.round_dp(4).to_string(), capped),
        (4, "3.9458".into(), false)
    );
    assert_eq!(assessment.year, Some(LATEST.parse().unwrap()));
    assert_eq!(assessment.price_day, Some(date("2026-12-22")));
    assert_eq!(
        (assessment.measures(), assessment.left_out.len()),
        ((11, 11), 0)
    );
    // A hundred crore shares at 110 rupees.
    let crore = assessment.market_value.unwrap() / Decimal::from(10_000_000);
    assert_eq!(crore.normalize().to_string(), "11000");
    let stopped = |c: &&Check| !matches!(c.state, CheckState::Passed | CheckState::NotChecked);
    assert_eq!(assessment.checks.iter().find(stopped), None);
}

#[test]
fn every_score_names_its_sources() {
    let case = Case::company();
    for score in case.assess().factors.iter().flat_map(|f| &f.scores) {
        assert!(
            !score.figures.is_empty() || !score.closes.is_empty(),
            "{score:?}"
        );
    }
    let debt = case.score(Measure::DebtToEquity);
    let metrics: Vec<_> = debt.figures.iter().map(|f| f.figure.metric).collect();
    assert_eq!(
        metrics,
        [
            Metric::BorrowingsNonCurrent,
            Metric::BorrowingsCurrent,
            Metric::EquityOwners
        ]
    );
    let fall = case.score(Measure::LargestFall);
    let days: Vec<_> = fall.closes.iter().map(|(day, _)| day.to_string()).collect();
    assert_eq!(days, ["2021-12-23", "2023-06-02"]);
}

#[test]
fn a_loss_in_the_latest_year_caps_the_stars() {
    let mut case = Case::company();
    case.set(Metric::NetProfitOwners, LATEST, "-10");
    case.set_rupees(Metric::BasicEps, LATEST, "-0.1");
    // Everything else is as good as it gets.
    case.set(Metric::Revenue, LATEST, "9000");
    case.set(Metric::BorrowingsNonCurrent, YEAR_END, "0");
    case.prices = market(&[
        ("2021-12-23", "10"),
        ("2026-10-01", "12.5"),
        ("2026-12-01", "15"),
    ]);
    let Verdict::Rated {
        stars,
        points,
        capped,
    } = case.assess().verdict
    else {
        panic!()
    };
    assert!(points > Decimal::from(3), "{points}");
    assert_eq!((stars, capped), (2, true));
    assert_eq!(case.score(Measure::PriceToEarnings).points, 1);
    assert_eq!(case.score(Measure::LossYears).points, 3);

    // An earlier loss costs points and caps nothing.
    let mut case = Case::company();
    case.set(Metric::NetProfitOwners, YEARS[4], "-10");
    assert_eq!(case.score(Measure::LossYears).points, 3);
    assert!(matches!(
        case.assess().verdict,
        Verdict::Rated { capped: false, .. }
    ));
}

#[test]
fn growth_from_a_loss_follows_a_fixed_rule() {
    let mut case = Case::company();
    case.set(Metric::NetProfitOwners, YEARS[4], "-400");
    let score = case.score(Measure::ProfitGrowth);
    assert_eq!(
        (score.points, value(&score).contains("back to a profit")),
        (3, true)
    );
    case.set(Metric::NetProfitOwners, LATEST, "-300");
    let score = case.score(Measure::ProfitGrowth);
    assert_eq!(
        (score.points, value(&score).contains("either year")),
        (1, true)
    );
    case.set(Metric::NetProfitOwners, YEARS[4], "400");
    let score = case.score(Measure::ProfitGrowth);
    assert_eq!((score.points, value(&score).contains("is gone")), (1, true));
}

/// One good year after a bad one is no growth when the years before it are
/// known.
#[test]
fn growth_counts_all_years_in_a_row() {
    let mut case = Case::company();
    for (year, revenue) in YEARS.iter().zip(["4600", "3000", "4000", "4100", "4600"]) {
        case.set(Metric::Revenue, year, revenue);
    }
    let score = case.score(Measure::RevenueGrowth);
    assert_eq!((value(&score).as_str(), score.points), ("0", 2));
    let years: Vec<_> = score
        .figures
        .iter()
        .map(|f| f.figure.period.end())
        .collect();
    assert_eq!(years, [date("2026-03-31"), date("2022-03-31")]);

    // A year that is missing in between ends the row.
    case.drop(Metric::Revenue, YEARS[2]);
    assert_eq!(value(&case.score(Measure::RevenueGrowth)), "53.33");
}

#[test]
fn growth_stops_where_the_business_was_another_one() {
    let mut case = Case::company();
    for (year, revenue) in YEARS.iter().zip(["1210", "1100", "1000", "9000", "9000"]) {
        case.set(Metric::Revenue, year, revenue);
    }
    let crore = |raw: i64| Decimal::from(raw * 10_000_000);
    let of = |f: &&mut StoredFigure, year: &str| {
        f.figure.metric == Metric::Revenue && f.figure.period == year.parse().unwrap()
    };
    // The filing before gave the third year with a part that was sold since.
    let third = case.figures.iter_mut().find(|f| of(f, YEARS[2])).unwrap();
    third.before = Some(crore(9500));
    assert_eq!(value(&case.score(Measure::RevenueGrowth)), "10");
    // Without that hint the years look like one row.
    let third = case.figures.iter_mut().find(|f| of(f, YEARS[2])).unwrap();
    third.before = Some(crore(1010));
    assert!(value(&case.score(Measure::RevenueGrowth)).starts_with("-39"));
}

#[test]
fn profit_has_to_arrive_as_cash() {
    let mut case = Case::company();
    for (cash, points) in [("100", 1), ("161", 2), ("260", 3), ("400", 5)] {
        for year in YEARS {
            case.set(Metric::CashFromOperations, year, cash);
        }
        assert_eq!(
            case.score(Measure::CashBehindProfit).points,
            points,
            "{cash}"
        );
    }
    // The two oldest years may lack it.
    case.drop(Metric::CashFromOperations, YEARS[3]);
    assert_eq!(case.score(Measure::CashBehindProfit).figures.len(), 6);
    // Losses give no share of a profit.
    for year in YEARS {
        case.set(Metric::NetProfitOwners, year, "-10");
    }
    let score = case.score(Measure::CashBehindProfit);
    assert_eq!(
        (score.points, value(&score).contains("no profit")),
        (3, true)
    );
}

#[test]
fn a_measure_that_may_be_missing_is_named() {
    let mut case = Case::company();
    case.drop(Metric::CashFromOperations, PREVIOUS);
    case.drop(Metric::BorrowingsCurrent, YEAR_END);
    let assessment = case.assess();
    let left_out: Vec<_> = assessment.left_out.iter().map(|l| l.measure).collect();
    assert_eq!(left_out, [Measure::CashBehindProfit, Measure::DebtToEquity]);
    assert_eq!(assessment.measures(), (9, 11));
    assert!(
        assessment.left_out[1]
            .because
            .contains("Borrowings, current is not stored")
    );
    // The part is the average of the measures that are there.
    assert_eq!(assessment.factors[0].points, Some(Decimal::from(5)));
    assert_eq!(case.stars(), 4);
}

#[test]
fn little_debt_shows_in_all_that_is_owed() {
    let mut case = Case::company();
    case.drop(Metric::BorrowingsCurrent, YEAR_END);
    case.set(Metric::TotalLiabilities, YEAR_END, "500");
    case.set(Metric::TotalAssets, YEAR_END, "2900");
    let score = case.score(Measure::DebtToEquity);
    assert_eq!(
        (score.points, value(&score).contains("less than")),
        (5, true)
    );
    // One figure for all borrowings comes before the two parts.
    case.set(Metric::Borrowings, YEAR_END, "230");
    assert_eq!(value(&case.score(Measure::DebtToEquity)), "0.1");
}

#[test]
fn trusts_and_funds_get_no_stars() {
    for (kind, word) in [
        (EntityKind::Reit, "Property trusts"),
        (EntityKind::Fund, "Funds and shell companies"),
    ] {
        let mut case = Case::company();
        case.kind = kind;
        assert!(case.refusal().starts_with(word));
        assert!(case.assess().factors.is_empty());
    }
}

#[test]
fn negative_equity_scores_lowest() {
    let mut case = Case::company();
    case.set(Metric::EquityOwners, YEAR_END, "-100");
    for measure in [
        Measure::ReturnOnEquity,
        Measure::DebtToEquity,
        Measure::PriceToBook,
    ] {
        assert_eq!(case.score(measure).points, 1, "{measure:?}");
    }
    assert!(case.stars() < 4);
}

#[test]
fn each_missing_figure_stops_the_rating() {
    use Metric::*;
    let needed = [
        (Revenue, LATEST),
        (Revenue, PREVIOUS),
        (EquityOwners, YEAR_END),
        (TotalAssets, YEAR_END),
        (FaceValue, QUARTER_END),
        (BasicEps, LATEST),
    ];
    for (metric, period) in needed {
        let mut case = Case::company();
        case.drop(metric, period);
        let Verdict::NotRated { reasons } = case.assess().verdict else {
            panic!("rated without {metric}");
        };
        assert!(
            reasons.iter().all(|r| r.contains(metric.label())),
            "{reasons:?}"
        );
    }
}

#[test]
fn three_years_in_a_row_are_needed() {
    let mut case = Case::company();
    case.drop(Metric::NetProfitOwners, YEARS[3]);
    // The fifth year no longer follows on, and three are enough.
    assert_eq!(case.score(Measure::LossYears).figures.len(), 3);
    case.drop(Metric::NetProfitOwners, YEARS[2]);
    let reason = case.refusal();
    assert!(reason.contains("3 full years in a row"), "{reason}");
    assert!(reason.contains("2026-03-31 and 2025-03-31"), "{reason}");

    // The year itself is stored, but the profit in it is not only the owners'.
    case.drop(Metric::NetProfitOwners, PREVIOUS);
    case.set(Metric::NetProfit, PREVIOUS, "410");
    let reason = case.refusal();
    assert!(
        reason.contains("Year to 31 Mar 2025: Net profit, owners of parent"),
        "{reason}"
    );

    let nothing = Case {
        figures: Vec::new(),
        prices: Vec::new(),
        ..case
    };
    let Verdict::NotRated { reasons } = nothing.assess().verdict else {
        panic!()
    };
    assert_eq!(reasons.len(), 2, "{reasons:?}");
}

#[test]
fn a_total_that_includes_minority_holders_is_not_the_owners() {
    let mut case = Case::company();
    case.drop(Metric::EquityOwners, YEAR_END);
    assert!(case.refusal().contains("Equity, owners of parent"));
    // One company alone has no minority holders.
    case.basis = Basis::Standalone;
    assert_eq!(value(&case.score(Measure::PriceToBook)), "4.58");
    // The totals of the older layout leave them out already.
    case.basis = Basis::Consolidated;
    for stored in &mut case.figures {
        stored.standard = AccountingStandard::IndianGaap;
    }
    assert_eq!(value(&case.score(Measure::PriceToBook)), "4.58");
}

#[test]
fn banks_have_their_own_rules() {
    let case = Case::bank();
    let assessment = case.assess();
    let measures: Vec<_> = assessment.factors[1]
        .scores
        .iter()
        .map(|s| s.measure)
        .collect();
    assert_eq!(
        measures,
        [
            Measure::LossYears,
            Measure::NetBadLoans,
            Measure::LargestFall
        ]
    );
    let bad_loans = case.score(Measure::NetBadLoans);
    assert_eq!((value(&bad_loans).as_str(), bad_loans.points), ("0.8", 4));
    // Capital plus reserves, and the steps for lenders.
    assert_eq!(value(&case.score(Measure::ReturnOnEquity)), "20");
    assert_eq!(case.score(Measure::PriceToEarnings).points, 3);
    assert_eq!(case.score(Measure::PriceToBook).points, 2);
    assert_eq!(case.stars(), 4);
}

#[test]
fn bad_loans_that_cannot_be_right_are_not_scored() {
    for (gross, net) in [
        // Left empty, filed as a percentage, and mixed up.
        ("0", "0"),
        ("0.0000002", "0.00000008"),
        ("320", "800"),
    ] {
        let mut case = Case::bank();
        case.set(Metric::GrossBadLoans, YEAR_END, gross);
        case.set(Metric::NetBadLoans, YEAR_END, net);
        let left_out = case.assess().left_out;
        assert!(left_out[0].because.contains("NPA amounts cannot be right"));
        assert_eq!(case.stars(), 4);
    }
    let mut case = Case::bank();
    case.drop(Metric::NetBadLoans, YEAR_END);
    let left_out = case.assess().left_out;
    assert!(left_out[0].because.contains("Net NPA is not stored"));
}

#[test]
fn other_lenders_are_judged_by_their_own_money() {
    let mut case = Case::company();
    case.kind = EntityKind::Nbfc;
    case.drop_all(Metric::BorrowingsCurrent);
    case.drop_all(Metric::BorrowingsNonCurrent);
    case.set(Metric::TotalAssets, YEAR_END, "20000");
    case.set(Metric::TotalLiabilities, YEAR_END, "17600");
    let score = case.score(Measure::EquityToAssets);
    assert_eq!((value(&score).as_str(), score.points), ("11.5", 3));
    assert_eq!(case.stars(), 4);
}

#[test]
fn a_balance_sheet_must_balance() {
    let mut case = Case::company();
    case.set(Metric::TotalLiabilities, YEAR_END, "3601");
    assert_eq!(case.check(CheckKind::BalanceSheet).0, CheckState::Passed);
    case.set(Metric::TotalLiabilities, YEAR_END, "3300");
    assert!(case.refusal().contains("5% below the assets"));
    case.drop(Metric::TotalLiabilities, YEAR_END);
    assert!(case.refusal().contains("cannot be checked"));
    case.set(Metric::EquityAndLiabilities, YEAR_END, "6000");
    assert_eq!(case.stars(), 4);
}

#[test]
fn quarters_that_do_not_add_up_are_flagged() {
    let mut case = Case::company();
    assert_eq!(case.check(CheckKind::Periods).0, CheckState::NotChecked);
    for (quarter, profit) in [
        ("2025-04-01..2025-06-30", "100"),
        ("2025-07-01..2025-09-30", "110"),
        ("2025-10-01..2025-12-31", "120"),
        ("2026-01-01..2026-03-31", "130"),
    ] {
        case.set(Metric::NetProfitOwners, quarter, profit);
    }
    assert_eq!(case.check(CheckKind::Periods).0, CheckState::Passed);
    case.set(Metric::NetProfitOwners, "2026-01-01..2026-03-31", "176");
    let (state, detail) = case.check(CheckKind::Periods);
    assert_eq!(state, CheckState::Flagged);
    assert!(
        detail.contains("quarters' profit is 10% above the year's"),
        "{detail}"
    );
    assert_eq!(case.stars(), 4);
}

#[test]
fn mixed_sources_are_noticed() {
    let mut case = Case::company();
    let stored = &mut case.figures[0];
    stored.isin_origin = IsinOrigin::User;
    stored.version = 2;
    stored.standard = AccountingStandard::IndianGaap;
    assert_eq!(case.check(CheckKind::Identity).0, CheckState::Flagged);
    assert_eq!(case.check(CheckKind::Basis).0, CheckState::Flagged);
    assert!(case.check(CheckKind::Revisions).1.contains("version 2"));
    assert_eq!(case.stars(), 4);

    case.figures[0].figure.currency = "USD".parse().unwrap();
    assert!(case.refusal().contains("amounts are in USD"));
}

#[test]
fn a_wrong_number_of_shares_is_not_used() {
    // Paid-up capital filed in lakh instead of rupees.
    let mut case = Case::company();
    case.set_rupees(Metric::PaidUpEquity, YEAR_END, "100000");
    assert!(
        case.refusal()
            .contains("far from the filed earnings per share")
    );

    // A bonus after the last results: past prices are halved, shares are not.
    let mut case = Case::company();
    case.rescaled_on = Some(date("2026-12-10"));
    assert!(case.refusal().contains("past prices changed on 2026-12-10"));
    case.rescaled_on = Some(date("2026-10-10"));
    assert_eq!(case.stars(), 4);
}

/// The number of shares doubled after the year, and so did nothing else.
#[test]
fn a_bonus_between_the_results_does_not_change_the_valuation() {
    let mut case = Case::company();
    case.set(Metric::PaidUpEquity, QUARTER_END, "2000");
    case.prices = market(&[("2021-12-23", "50"), ("2026-01-05", "55")]);
    assert_eq!(value(&case.score(Measure::PriceToEarnings)), "23.91");
    assert_eq!(value(&case.score(Measure::PriceToBook)), "4.78");
}

#[test]
fn prices_on_two_scales_are_not_mixed() {
    // A demerger inside the years that are compared.
    let mut case = Case::company();
    case.prices = market(&[("2021-12-23", "100"), ("2025-10-14", "60")]);
    assert!(
        case.refusal()
            .contains("moved -40% overnight to 2025-10-14")
    );

    // Long ago: the earlier prices are left out, and the fall is not a loss.
    case.prices = market(&[("2021-12-23", "100"), ("2023-10-16", "60")]);
    assert_eq!(case.check(CheckKind::Splits).0, CheckState::Flagged);
    assert_eq!(value(&case.score(Measure::LargestFall)), "0");
    assert_eq!(case.stars(), 4);

    // The limit of a normal day is not a jump.
    case.prices = market(&[("2021-12-23", "100"), ("2025-10-14", "80")]);
    assert_eq!(case.check(CheckKind::Splits).0, CheckState::Passed);
}

#[test]
fn a_year_of_prices_is_needed() {
    let mut case = Case::company();
    case.prices = market(&[("2026-01-05", "110")]);
    assert!(case.refusal().contains("One year of prices"));
    case.prices.clear();
    assert!(case.refusal().contains("No daily prices"));
}

#[test]
fn old_data_is_marked_and_too_old_data_is_not_rated() {
    let mut case = Case::company();
    case.prices_to = Some(date("2026-12-18"));
    let (state, detail) = case.check(CheckKind::Freshness);
    assert_eq!(state, CheckState::Flagged);
    assert!(detail.contains("prices after 2026-12-18"), "{detail}");

    // The results to December are due by 14 February.
    case.today = date("2027-02-14");
    case.prices.last_mut().unwrap().day = date("2027-02-12");
    assert!(!case.check(CheckKind::Freshness).1.contains("results"));
    case.today = date("2027-02-15");
    let (state, detail) = case.check(CheckKind::Freshness);
    assert_eq!(state, CheckState::Flagged);
    assert!(
        detail.contains("results to 2026-12-31 were due by 2027-02-14"),
        "{detail}"
    );

    // A small company that states no quarters reports again in May.
    let mut small = Case::company();
    small.drop(Metric::NetProfitOwners, LAST_QUARTER);
    small.set(Metric::NetProfitOwners, "2026-04-01..2026-09-30", "240");
    small.today = date("2027-05-30");
    small.prices.last_mut().unwrap().day = date("2027-05-28");
    assert!(!small.check(CheckKind::Freshness).1.contains("results"));

    case.today = date("2027-03-20");
    assert!(case.refusal().contains("the last price is from 2027-02-12"));
    // From then on the latest year is not known, and it may have been a loss.
    case.today = date("2027-05-31");
    case.prices.last_mut().unwrap().day = date("2027-05-28");
    assert!(
        case.refusal()
            .contains("year to 2027-03-31 were due by 2027-05-30")
    );
}

/// Files are not trusted, so no number in them may stop the program.
#[test]
fn absurd_figures_do_not_panic() {
    let tiny = Decimal::new(1, 28);
    let absurd = [
        Decimal::MAX,
        Decimal::MIN,
        Decimal::ZERO,
        tiny,
        -tiny,
        -Decimal::ONE,
    ];
    for start in [Case::company, Case::bank] {
        for value in absurd {
            for index in 0..start().figures.len() {
                let mut case = start();
                case.figures[index].figure.value = value;
                case.assess();
            }
            let mut case = start();
            case.figures.iter_mut().for_each(|f| f.figure.value = value);
            case.assess();
            if value > Decimal::ZERO {
                let mut case = start();
                let bars = case.prices.iter_mut().rev().take(300).step_by(2);
                bars.for_each(|bar| (bar.open, bar.close) = (value, value));
                case.assess();
                case.prices
                    .iter_mut()
                    .for_each(|b| (b.open, b.close) = (value, value));
                case.assess();
            }
        }
    }
}
