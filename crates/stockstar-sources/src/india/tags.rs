use std::{fmt, str::FromStr};

use stockstar_core::{AccountingStandard, EntityKind, Metric, UnknownCode};

/// The layout of a results filing. The same idea has different tags in
/// different layouts, so the layout is settled before any figure is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultsForm {
    IndAs,
    NbfcIndAs,
    Banking,
    /// Companies that still use the older Indian standards, mostly SMEs.
    NonIndAs,
}

impl ResultsForm {
    pub const ALL: [Self; 4] = [Self::IndAs, Self::NbfcIndAs, Self::Banking, Self::NonIndAs];

    pub const fn code(self) -> &'static str {
        match self {
            Self::IndAs => "ind-as",
            Self::NbfcIndAs => "nbfc",
            Self::Banking => "banking",
            Self::NonIndAs => "non-ind-as",
        }
    }

    pub const fn standard(self) -> AccountingStandard {
        match self {
            Self::IndAs | Self::NbfcIndAs => AccountingStandard::IndAs,
            Self::Banking | Self::NonIndAs => AccountingStandard::IndianGaap,
        }
    }

    pub const fn entity_kind(self) -> EntityKind {
        match self {
            Self::IndAs | Self::NonIndAs => EntityKind::General,
            Self::NbfcIndAs => EntityKind::Nbfc,
            Self::Banking => EntityKind::Bank,
        }
    }

    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

impl fmt::Display for ResultsForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.code())
    }
}

impl FromStr for ResultsForm {
    type Err = UnknownCode;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let found = Self::ALL.into_iter().find(|f| f.code() == raw);
        found.ok_or_else(|| UnknownCode::new("results form", raw))
    }
}

const COMPANY: u8 = ResultsForm::IndAs.bit();
const IND_AS: u8 = COMPANY | ResultsForm::NbfcIndAs.bit();
const BANK: u8 = ResultsForm::Banking.bit();
const OLD: u8 = ResultsForm::NonIndAs.bit();
const ALL: u8 = IND_AS | BANK | OLD;

/// Tag names, without prefix, and the forms in which each one applies.
///
/// Checked name by name against the SEBI tag lists of 31 January 2025 for each
/// form, as packaged in the public-domain project jugaad-xbrl 0.6.0. A wrong
/// name could not produce a wrong figure: the metric stays missing and the real
/// tag shows up as unmapped in `stockstar inspect`.
const TAGS: &[(&str, Metric, u8)] = &[
    ("RevenueFromOperations", Metric::Revenue, IND_AS | OLD),
    ("InterestEarned", Metric::InterestEarned, BANK),
    ("InterestExpended", Metric::InterestExpended, BANK),
    ("OtherIncome", Metric::OtherIncome, ALL),
    ("Income", Metric::TotalIncome, ALL),
    ("FinanceCosts", Metric::FinanceCosts, IND_AS | OLD),
    (
        "DepreciationDepletionAndAmortisationExpense",
        Metric::Depreciation,
        IND_AS,
    ),
    (
        "DepreciationAndAmortisationExpense",
        Metric::Depreciation,
        OLD,
    ),
    ("Expenses", Metric::TotalExpenses, IND_AS | OLD),
    ("ProfitBeforeTax", Metric::ProfitBeforeTax, IND_AS | OLD),
    (
        "ProfitLossFromOrdinaryActivitiesBeforeTax",
        Metric::ProfitBeforeTax,
        BANK,
    ),
    ("TaxExpense", Metric::TaxExpense, ALL),
    ("ProfitLossForPeriod", Metric::NetProfit, IND_AS),
    ("ProfitLossForThePeriod", Metric::NetProfit, BANK | OLD),
    (
        "ProfitOrLossAttributableToOwnersOfParent",
        Metric::NetProfitOwners,
        IND_AS,
    ),
    (
        "ProfitLossAfterTaxesMinorityInterestAndShareOfProfitLossOfAssociates",
        Metric::NetProfitOwners,
        BANK,
    ),
    (
        "BasicEarningsLossPerShareFromContinuingAndDiscontinuedOperations",
        Metric::BasicEps,
        IND_AS | OLD,
    ),
    (
        "BasicEarningsPerShareAfterExtraordinaryItems",
        Metric::BasicEps,
        BANK,
    ),
    (
        "DilutedEarningsLossPerShareFromContinuingAndDiscontinuedOperations",
        Metric::DilutedEps,
        IND_AS | OLD,
    ),
    (
        "DilutedEarningsPerShareAfterExtraordinaryItems",
        Metric::DilutedEps,
        BANK,
    ),
    ("Assets", Metric::TotalAssets, ALL),
    ("Equity", Metric::TotalEquity, IND_AS),
    ("ShareholdersFunds", Metric::TotalEquity, OLD),
    (
        "EquityAttributableToOwnersOfParent",
        Metric::EquityOwners,
        IND_AS,
    ),
    ("ReservesAndSurplus", Metric::ReservesAndSurplus, BANK | OLD),
    ("Liabilities", Metric::TotalLiabilities, IND_AS),
    (
        "EquityAndLiabilities",
        Metric::EquityAndLiabilities,
        IND_AS | OLD,
    ),
    ("CapitalAndLiabilities", Metric::EquityAndLiabilities, BANK),
    (
        "BorrowingsNoncurrent",
        Metric::BorrowingsNonCurrent,
        COMPANY,
    ),
    ("BorrowingsCurrent", Metric::BorrowingsCurrent, COMPANY),
    ("LongTermBorrowings", Metric::BorrowingsNonCurrent, OLD),
    ("ShortTermBorrowings", Metric::BorrowingsCurrent, OLD),
    ("Deposits", Metric::Deposits, BANK),
    ("Advances", Metric::Advances, BANK),
    ("GrossNonPerformingAssets", Metric::GrossBadLoans, BANK),
    ("NonPerformingAssets", Metric::NetBadLoans, BANK),
    ("PaidUpValueOfEquityShareCapital", Metric::PaidUpEquity, ALL),
    ("FaceValueOfEquityShareCapital", Metric::FaceValue, ALL),
    (
        "CashFlowsFromUsedInOperatingActivities",
        Metric::CashFromOperations,
        ALL,
    ),
];

pub(super) fn metric_for(tag: &str, form: ResultsForm) -> Option<Metric> {
    let found = TAGS
        .iter()
        .find(|(name, _, forms)| *name == tag && forms & form.bit() != 0);
    found.map(|&(_, metric, _)| metric)
}

/// Results filings use tags published by BSE (older files) or SEBI (newer
/// files). The date inside the namespace changes with each release.
pub(super) fn is_results_namespace(namespace: &str) -> bool {
    let last = namespace.trim_end_matches('/').rsplit('/').next();
    matches!(last, Some("in-bse-fin" | "in-capmkt"))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn each_metric_has_one_tag_per_form() {
        for form in ResultsForm::ALL {
            let mut seen = HashSet::new();
            for (tag, metric, forms) in TAGS {
                if forms & form.bit() != 0 {
                    assert!(seen.insert(metric), "{form}: {tag} repeats {metric}");
                }
            }
        }
    }

    #[test]
    fn net_profit_depends_on_the_form() {
        use ResultsForm::*;
        assert_eq!(
            metric_for("ProfitLossForPeriod", IndAs),
            Some(Metric::NetProfit)
        );
        assert_eq!(metric_for("ProfitLossForPeriod", Banking), None);
        assert_eq!(
            metric_for("ProfitLossForThePeriod", Banking),
            Some(Metric::NetProfit)
        );
    }

    #[test]
    fn recognises_results_namespaces_of_any_date() {
        assert!(is_results_namespace(
            "http://www.sebi.gov.in/xbrl/2026-01-31/in-capmkt"
        ));
        assert!(is_results_namespace(
            "http://www.bseindia.com/xbrl/fin/2020-03-31/in-bse-fin"
        ));
        assert!(!is_results_namespace("http://fasb.org/us-gaap/2025"));
        assert!(!is_results_namespace(""));
    }
}
