//! A made-up company that files with the SEC. Amounts are in millions.

use super::*;
use crate::{DollarRate, Market, NewerFiling};

const YEARS: [&str; 5] = [
    "2025-01-01..2025-12-31",
    "2024-01-01..2024-12-31",
    "2023-01-01..2023-12-31",
    "2022-01-01..2022-12-31",
    "2021-01-01..2021-12-31",
];
const YEAR_END: &str = "2025-12-31";
const LAST_QUARTER: &str = "2026-07-01..2026-09-30";
/// The days for which the cover pages of the last yearly and quarterly reports
/// count the shares.
const YEAR_COVER: &str = "2026-02-13";
const LAST_COVER: &str = "2026-10-23";

struct Filer {
    case: Case,
    name: &'static str,
    form: &'static str,
    newer: Option<NewerFiling>,
    rate: Option<DollarRate>,
}

impl Filer {
    /// A thousand million shares at 60 dollars, with 5 dollars of profit each.
    fn new() -> Self {
        use Metric::*;
        let mut filer = Self {
            case: Case::company(),
            name: "Example Inc.",
            form: "10-K",
            newer: None,
            rate: None,
        };
        filer.case.figures.clear();
        filer.case.prices = market(&[
            ("2021-12-23", "40"),
            ("2025-06-02", "50"),
            ("2026-06-01", "60"),
        ]);
        for (year, profit) in YEARS.iter().zip(["5000", "4500", "4000", "3500", "3000"]) {
            filer.set(NetProfitOwners, year, profit);
            filer.set(CashFromOperations, year, "5000");
            filer.set(Revenue, year, "40000");
        }
        for (metric, value) in [
            (EquityOwners, "20000"),
            (TotalAssets, "50000"),
            (EquityAndLiabilities, "50000"),
            (Borrowings, "10000"),
        ] {
            filer.set(metric, YEAR_END, value);
        }
        filer.exact(DilutedEps, YEARS[0], "5");
        filer.set(PublicFloat, "2025-06-30", "45000");
        filer.set(AverageShares, YEARS[0], "1000");
        filer.set(SharesOutstanding, YEAR_COVER, "990");
        filer.set(AverageShares, LAST_QUARTER, "1010");
        filer.set(SharesOutstanding, LAST_COVER, "1000");
        filer.set(NetProfitOwners, LAST_QUARTER, "1300");
        filer
    }

    fn set(&mut self, metric: Metric, period: &str, millions: &str) {
        let full = millions.parse::<Decimal>().unwrap() * Decimal::from(1_000_000);
        self.exact(metric, period, &full.to_string());
    }

    fn exact(&mut self, metric: Metric, period: &str, value: &str) {
        self.case.set_rupees(metric, period, value);
        let stored = self.case.figures.last_mut().unwrap();
        stored.figure.currency = match metric.kind().is_count() {
            true => Currency::NONE,
            false => Currency::USD,
        };
        stored.isin_origin = IsinOrigin::Registrant;
        stored.standard = AccountingStandard::UsGaap;
        stored.audited = Some(!period.starts_with("2026-07"));
        // One filing holds the figures of three years.
        stored.file_name = "0000000001-26-000001".into();
    }

    /// Keeps the books in another currency.
    fn abroad(&mut self, code: &str) {
        let currency = code.parse().unwrap();
        for stored in &mut self.case.figures {
            if !stored.figure.metric.kind().is_count() {
                stored.figure.currency = currency;
            }
        }
        self.case.drop_all(Metric::PublicFloat);
        self.form = "20-F";
    }

    fn assess(&self) -> Assessment {
        assess(&Evidence {
            kind: self.case.kind,
            basis: Basis::Consolidated,
            figures: &self.case.figures,
            prices: &self.case.prices,
            prices_to: self.case.prices_to,
            rescaled_on: self.case.rescaled_on,
            today: self.case.today,
            us: Some(UsShare {
                name: self.name,
                yearly_form: Some(self.form),
                newer: self.newer.as_ref(),
                rate: self.rate.as_ref(),
            }),
            service: None,
        })
    }

    fn stars(&self) -> u8 {
        match self.assess().verdict {
            Verdict::Rated { stars, .. } => stars,
            Verdict::NotRated { reasons } => panic!("not rated: {reasons:?}"),
        }
    }

    fn reasons(&self) -> String {
        match self.assess().verdict {
            Verdict::NotRated { reasons } => reasons.join("\n"),
            other => panic!("{other:?}"),
        }
    }

    fn read(&self, measure: Measure) -> String {
        let scores = self.assess().factors.into_iter().flat_map(|f| f.scores);
        value(&scores.into_iter().find(|s| s.measure == measure).unwrap())
    }

    fn check(&self, kind: CheckKind) -> (CheckState, String) {
        let checks = self.assess().checks.into_iter();
        let check = checks.into_iter().find(|c| c.kind == kind).unwrap();
        (check.state, check.detail)
    }
}

#[test]
fn a_company_in_the_united_states_is_rated() {
    let filer = Filer::new();
    assert_eq!(filer.read(Measure::PriceToEarnings), "12");
    assert_eq!(filer.read(Measure::PriceToBook), "3");
    assert_eq!(filer.read(Measure::DebtToEquity), "0.5");
    let assessment = filer.assess();
    assert_eq!(assessment.measures(), (11, 11));
    let value = assessment.market_value.unwrap();
    assert_eq!(value, Decimal::from(60_000_000_000_i64));
    let stopped = |c: &&Check| !matches!(c.state, CheckState::Passed | CheckState::NotChecked);
    assert_eq!(assessment.checks.iter().find(stopped), None);
    let (_, detail) = filer.check(CheckKind::Shares);
    assert!(detail.contains("counted on 2026-10-23"), "{detail}");
    assert!(detail.contains("filed for 2025-06-30"), "{detail}");
    assert_eq!(filer.stars(), 4);
}

#[test]
fn counts_in_thousands_are_noticed() {
    // The average is filed in thousands. The cover page still fits the profit.
    let mut filer = Filer::new();
    filer.set(Metric::AverageShares, YEARS[0], "1");
    assert_eq!(filer.read(Measure::PriceToEarnings), "12");
    // Then neither of them does.
    filer.set(Metric::SharesOutstanding, YEAR_COVER, "0.99");
    assert!(
        filer
            .reasons()
            .contains("is not the filed earnings per share")
    );

    // Only the last cover page is in thousands.
    let mut filer = Filer::new();
    filer.set(Metric::SharesOutstanding, LAST_COVER, "1");
    assert!(
        filer
            .reasons()
            .contains("the cover page counts 1,000,000 shares")
    );
    // One of two kinds of shares.
    filer.set(Metric::SharesOutstanding, LAST_COVER, "700");
    assert!(filer.reasons().contains("counts 700,000,000 shares"));
    filer.set(Metric::SharesOutstanding, LAST_COVER, "900");
    assert_eq!(filer.read(Measure::PriceToEarnings), "10.8");
}

#[test]
fn preferred_dividends_do_not_belong_to_the_shares() {
    let mut filer = Filer::new();
    filer.exact(Metric::DilutedEps, YEARS[0], "4");
    assert!(
        filer
            .reasons()
            .contains("is not the filed earnings per share")
    );
    filer.set(Metric::NetProfitOrdinary, YEARS[0], "4000");
    assert_eq!(filer.read(Measure::PriceToEarnings), "15");
    // The return on equity is still that of all owners.
    assert_eq!(filer.read(Measure::ReturnOnEquity), "25");
}

/// Banks often have preferred shares, whose part of the equity is not behind
/// the ordinary ones.
#[test]
fn the_price_to_book_leaves_preferred_shares_out() {
    let mut filer = Filer::new();
    assert_eq!(filer.read(Measure::PriceToBook), "3");
    filer.set(Metric::EquityPreferred, YEAR_END, "5000");
    assert_eq!(filer.read(Measure::PriceToBook), "4");
    // The return is that of all owners, and so is the profit.
    assert_eq!(filer.read(Measure::ReturnOnEquity), "25");
}

/// Broadcom and others state one profit, as nobody else owns a part of them.
#[test]
fn the_total_counts_when_the_earnings_per_share_show_no_minority() {
    let mut filer = Filer::new();
    let years = [
        ("5000", "5"),
        ("4500", "4.5"),
        ("4000", "4"),
        ("3500", "3.5"),
        ("3000", "3"),
    ];
    for (year, (profit, eps)) in YEARS.iter().zip(years) {
        filer.set(Metric::NetProfit, year, profit);
        filer.case.drop(Metric::NetProfitOwners, year);
        filer.exact(Metric::DilutedEps, year, eps);
        filer.set(Metric::AverageShares, year, "1000");
    }
    filer.set(Metric::TotalEquity, YEAR_END, "20000");
    filer.case.drop(Metric::EquityOwners, YEAR_END);
    assert_eq!(filer.read(Measure::PriceToEarnings), "12");
    assert_eq!(filer.read(Measure::PriceToBook), "3");
    assert_eq!(filer.stars(), 4);
    // Two percent belong to somebody else, or the shares are unknown.
    filer.exact(Metric::DilutedEps, YEARS[0], "4.9");
    let reasons = filer.reasons();
    let missing = "owners of parent is not stored";
    assert_eq!(reasons.matches(missing).count(), 1, "{reasons}");
    filer.exact(Metric::DilutedEps, YEARS[0], "5");
    filer.case.drop(Metric::AverageShares, YEARS[0]);
    assert!(filer.reasons().contains("owners of parent is not stored"));
}

/// Companies with two kinds of shares count each kind apart on the cover, which
/// the open data leaves out.
#[test]
fn the_price_has_to_belong_to_the_shares_that_are_counted() {
    let mut filer = Filer::new();
    filer.case.drop_all(Metric::SharesOutstanding);
    assert_eq!(filer.read(Measure::PriceToEarnings), "12.12");
    // One share of the listed kind is a small part of the counted kind.
    for bar in &mut filer.case.prices {
        (bar.open, bar.close) = (
            bar.open / Decimal::from(1500),
            bar.close / Decimal::from(1500),
        );
    }
    let reasons = filer.reasons();
    assert!(
        reasons.contains("so the price is not the one of these shares"),
        "{reasons}"
    );
    assert_eq!(filer.assess().market_value, None);
}

#[test]
fn a_share_can_stand_for_several() {
    let mut filer = Filer::new();
    filer.abroad("USD");
    filer.name = "Example Ltd. American Depositary Shares, each representing five (5)";
    // 200 million listed shares at 60 dollars.
    assert_eq!(filer.read(Measure::PriceToEarnings), "2.4");
    assert!(filer.check(CheckKind::Shares).1.contains("stands for 5"));
    for unstated in ["Example Ltd. ADS", "Example Limited"] {
        filer.name = unstated;
        assert!(
            filer.reasons().contains("does not say how many shares"),
            "{unstated}"
        );
    }
    filer.name = "Example Ltd. Ordinary Shares";
    assert_eq!(filer.read(Measure::PriceToEarnings), "12");
    // Companies from Canada list their own shares.
    filer.name = "Example Limited";
    filer.form = "40-F";
    assert_eq!(filer.read(Measure::PriceToEarnings), "12");
}

#[test]
fn amounts_in_another_currency_need_the_rate_of_the_day() {
    let mut filer = Filer::new();
    filer.abroad("EUR");
    filer.name = "Example N.V. New York Registry Shares";
    assert!(filer.reasons().contains("no exchange rate from USD to EUR"));
    let rate = |code: &str, day: &str| DollarRate {
        currency: code.parse().unwrap(),
        per_dollar: "0.8".parse().unwrap(),
        day: date(day),
    };
    filer.rate = Some(rate("EUR", "2026-12-22"));
    assert_eq!(filer.read(Measure::PriceToEarnings), "9.6");
    // The market value stays in the currency of the prices.
    let value = filer.assess().market_value.unwrap();
    assert_eq!(value, Decimal::from(60_000_000_000_i64));
    let (state, detail) = filer.check(CheckKind::Basis);
    assert_eq!(state, CheckState::Passed);
    assert!(detail.contains("0.8 EUR for a dollar"), "{detail}");

    filer.rate = Some(rate("EUR", "2026-11-02"));
    assert!(filer.reasons().contains("is from 2026-11-02"));
    filer.rate = Some(rate("JPY", "2026-12-22"));
    assert!(filer.reasons().contains("no exchange rate from USD to EUR"));
}

#[test]
fn results_that_the_data_lacks_are_named() {
    let mut filer = Filer::new();
    let newer = |form: &str, end: &str| {
        Some(NewerFiling {
            form: form.into(),
            period_end: date(end),
            filed: date("2026-12-18"),
        })
    };
    filer.newer = newer("10-Q", "2026-12-04");
    let (state, detail) = filer.check(CheckKind::Freshness);
    assert_eq!(state, CheckState::Flagged);
    assert!(detail.contains("as form 10-Q"), "{detail}");
    assert_eq!(filer.stars(), 4);
    // A whole year that is not in the data can have been a loss.
    filer.newer = newer("20-F", "2026-12-04");
    assert!(filer.reasons().contains("as form 20-F"));
}

#[test]
fn results_are_due_as_the_sec_asks_for_them() {
    let mut filer = Filer::new();
    let mut on = |form: &'static str, day: &str| {
        filer.form = form;
        filer.name = "Example Ltd. Ordinary Shares";
        filer.case.today = date(day);
        filer.case.prices.last_mut().unwrap().day = date(day).yesterday().unwrap();
        filer.check(CheckKind::Freshness).0
    };
    assert_eq!(on("10-K", "2027-04-07"), CheckState::Flagged);
    assert_eq!(on("10-K", "2027-04-08"), CheckState::Failed);
    // Companies from other countries have more time, and no quarters.
    assert_eq!(on("20-F", "2027-04-08"), CheckState::Flagged);
    assert_eq!(on("20-F", "2027-05-10"), CheckState::Failed);
}

#[test]
fn quarterly_reports_do_not_make_a_year() {
    let mut filer = Filer::new();
    // The last twelve months, as some companies state them each quarter.
    filer.set(Metric::NetProfitOwners, "2025-10-01..2026-09-30", "5200");
    filer.case.figures.last_mut().unwrap().audited = Some(false);
    assert_eq!(filer.assess().year, Some(YEARS[0].parse().unwrap()));
}

#[test]
fn a_bank_in_the_united_states_does_without_bad_loans() {
    let mut filer = Filer::new();
    filer.case.kind = EntityKind::Bank;
    let assessment = filer.assess();
    let left_out: Vec<_> = assessment.left_out.iter().map(|l| l.measure).collect();
    assert_eq!(left_out, [Measure::NetBadLoans]);
    let (used, all) = assessment.measures();
    assert_eq!(all, used + 1);
    // Its income after interest counts, or else the interest it earned.
    assert_eq!(filer.read(Measure::RevenueGrowth), "0");
    filer.case.drop(Metric::Revenue, YEARS[1]);
    for (year, interest) in YEARS.iter().zip(["110", "100"]) {
        filer.set(Metric::InterestEarned, year, interest);
    }
    assert_eq!(filer.read(Measure::RevenueGrowth), "10");
    assert!((1..=5).contains(&filer.stars()));
}

#[test]
fn a_jump_in_the_price_can_be_real_news() {
    let mut filer = Filer::new();
    filer.case.prices = market(&[("2021-12-23", "150"), ("2025-06-02", "50")]);
    let (state, detail) = filer.check(CheckKind::Splits);
    assert_eq!(state, CheckState::Flagged);
    assert!(detail.contains("earlier prices are not used"), "{detail}");
    assert_eq!(filer.read(Measure::LargestFall), "0");
    // A split after the last count makes the count useless.
    filer.case.rescaled_on = Some(date("2026-12-14"));
    assert!(
        filer
            .reasons()
            .contains("past prices changed on 2026-12-14")
    );
}

#[test]
fn absurd_figures_do_not_panic() {
    let tiny = Decimal::new(1, 28);
    for value in [Decimal::MAX, Decimal::MIN, Decimal::ZERO, tiny, -tiny] {
        for index in 0..Filer::new().case.figures.len() {
            let mut filer = Filer::new();
            filer.case.figures[index].figure.value = value;
            filer.assess();
        }
        let mut filer = Filer::new();
        filer.rate = Some(DollarRate {
            currency: Currency::USD,
            per_dollar: value,
            day: date("2026-12-22"),
        });
        filer
            .case
            .figures
            .iter_mut()
            .for_each(|f| f.figure.value = value);
        filer.assess();
    }
    assert_eq!(Market::UnitedStates.currency(), Currency::USD);
}
