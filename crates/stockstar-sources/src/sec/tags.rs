//! Which tags of the two accounting standards stand for which figure.

use stockstar_core::{AccountingStandard, EntityKind, Metric};

use super::debt;

/// The name of a set of tags in the data of the SEC.
pub(super) const TAXONOMIES: [(&str, AccountingStandard); 2] = [
    ("us-gaap", AccountingStandard::UsGaap),
    ("ifrs-full", AccountingStandard::Ifrs),
];

/// The name of the set of tags for the cover page.
pub(super) const COVER: &str = "dei";
pub(super) const COVER_TAGS: [(Metric, &str); 2] = [
    (
        Metric::SharesOutstanding,
        "EntityCommonStockSharesOutstanding",
    ),
    (Metric::PublicFloat, "EntityPublicFloat"),
];

/// Tags for each figure. When a filing gives several for the same period, the
/// first one counts: the total comes before a part of it.
const US_GAAP: &[(Metric, &[&str])] = &[
    (
        Metric::Revenue,
        &[
            "Revenues",
            // Banks and brokers state their revenue after interest paid.
            "RevenuesNetOfInterestExpense",
            "RevenueFromContractWithCustomerExcludingAssessedTax",
            "RevenueFromContractWithCustomerIncludingAssessedTax",
            "SalesRevenueNet",
            // Suppliers of power, gas and water.
            "RegulatedAndUnregulatedOperatingRevenue",
        ],
    ),
    (
        Metric::InterestEarned,
        &["InterestAndDividendIncomeOperating"],
    ),
    (Metric::TotalExpenses, &["CostsAndExpenses"]),
    (Metric::GrossProfit, &["GrossProfit"]),
    (Metric::OperatingProfit, &["OperatingIncomeLoss"]),
    (
        Metric::Depreciation,
        &[
            "DepreciationDepletionAndAmortization",
            "DepreciationAmortizationAndAccretionNet",
            "DepreciationAndAmortization",
        ],
    ),
    (
        Metric::ProfitBeforeTax,
        &[
            "IncomeLossFromContinuingOperationsBeforeIncomeTaxesExtraordinaryItemsNoncontrollingInterest",
            "IncomeLossFromContinuingOperationsBeforeIncomeTaxesMinorityInterestAndIncomeLossFromEquityMethodInvestments",
        ],
    ),
    (Metric::TaxExpense, &["IncomeTaxExpenseBenefit"]),
    (Metric::NetProfit, &["ProfitLoss"]),
    (Metric::NetProfitOwners, &["NetIncomeLoss"]),
    (
        Metric::NetProfitMinority,
        &["NetIncomeLossAttributableToNoncontrollingInterest"],
    ),
    (
        Metric::NetProfitOrdinary,
        &[
            "NetIncomeLossAvailableToCommonStockholdersBasic",
            "NetIncomeLossAvailableToCommonStockholdersDiluted",
        ],
    ),
    // Some companies that gave up no part of their business tag only the
    // earnings of what they go on with. A rating compares them with the profit.
    (
        Metric::BasicEps,
        &[
            "EarningsPerShareBasic",
            "EarningsPerShareBasicAndDiluted",
            "IncomeLossFromContinuingOperationsPerBasicShare",
        ],
    ),
    (
        Metric::DilutedEps,
        &[
            "EarningsPerShareDiluted",
            "EarningsPerShareBasicAndDiluted",
            "IncomeLossFromContinuingOperationsPerDilutedShare",
        ],
    ),
    (Metric::TotalAssets, &["Assets"]),
    (
        Metric::TotalEquity,
        &["StockholdersEquityIncludingPortionAttributableToNoncontrollingInterest"],
    ),
    (Metric::EquityOwners, &["StockholdersEquity"]),
    (Metric::EquityMinority, &["MinorityInterest"]),
    // The first two are what was paid for them. The others can be a face value
    // of next to nothing.
    (
        Metric::EquityPreferred,
        &[
            "PreferredStockIncludingAdditionalPaidInCapitalNetOfDiscount",
            "PreferredStockIncludingAdditionalPaidInCapital",
            "PreferredStockValueOutstanding",
            "PreferredStockValue",
        ],
    ),
    (Metric::TotalLiabilities, &["Liabilities"]),
    (
        Metric::EquityAndLiabilities,
        &["LiabilitiesAndStockholdersEquity"],
    ),
    (
        Metric::BorrowingsNonCurrent,
        &[
            "LongTermDebtNoncurrent",
            "LongTermDebtAndCapitalLeaseObligations",
        ],
    ),
    (Metric::BorrowingsCurrent, &["DebtCurrent"]),
    // These are added up and do not stand for one another.
    (Metric::Borrowings, debt::TAGS),
    (Metric::Deposits, &["Deposits"]),
    (
        Metric::CashFromOperations,
        &["NetCashProvidedByUsedInOperatingActivities"],
    ),
    (Metric::SharesOutstanding, &["CommonStockSharesOutstanding"]),
    (
        Metric::AverageShares,
        &[
            "WeightedAverageNumberOfDilutedSharesOutstanding",
            "WeightedAverageNumberOfShareOutstandingBasicAndDiluted",
        ],
    ),
];

const US_GAAP_INTEREST: &[&str] = &[
    "InterestExpense",
    "InterestExpenseOperating",
    "InterestExpenseNonoperating",
];

/// Only a part of the revenue of an insurer. It is read to notice a total that
/// leaves it out, and never stands for the total.
pub(super) const INSURANCE_REVENUE: &str = "InsuranceRevenue";

const IFRS: &[(Metric, &[&str])] = &[
    (
        Metric::Revenue,
        &[
            "Revenue",
            "RevenueFromContractsWithCustomers",
            INSURANCE_REVENUE,
        ],
    ),
    (
        Metric::InterestEarned,
        &["InterestRevenueCalculatedUsingEffectiveInterestMethod"],
    ),
    (Metric::InterestExpended, &["InterestExpense"]),
    (Metric::FinanceCosts, &["FinanceCosts"]),
    (Metric::GrossProfit, &["GrossProfit"]),
    (
        Metric::OperatingProfit,
        &["ProfitLossFromOperatingActivities"],
    ),
    (
        Metric::Depreciation,
        &["DepreciationAndAmortisationExpense"],
    ),
    (Metric::ProfitBeforeTax, &["ProfitLossBeforeTax"]),
    (
        Metric::TaxExpense,
        &["IncomeTaxExpenseContinuingOperations"],
    ),
    (Metric::NetProfit, &["ProfitLoss"]),
    (
        Metric::NetProfitOwners,
        &["ProfitLossAttributableToOwnersOfParent"],
    ),
    (
        Metric::NetProfitMinority,
        &["ProfitLossAttributableToNoncontrollingInterests"],
    ),
    (
        Metric::NetProfitOrdinary,
        &["ProfitLossAttributableToOrdinaryEquityHoldersOfParentEntity"],
    ),
    (
        Metric::BasicEps,
        &[
            "BasicEarningsLossPerShare",
            "BasicAndDilutedEarningsLossPerShare",
        ],
    ),
    (
        Metric::DilutedEps,
        &[
            "DilutedEarningsLossPerShare",
            "BasicAndDilutedEarningsLossPerShare",
        ],
    ),
    (Metric::TotalAssets, &["Assets"]),
    (Metric::TotalEquity, &["Equity"]),
    (
        Metric::EquityOwners,
        &["EquityAttributableToOwnersOfParent"],
    ),
    (Metric::EquityMinority, &["NoncontrollingInterests"]),
    (Metric::TotalLiabilities, &["Liabilities"]),
    (Metric::EquityAndLiabilities, &["EquityAndLiabilities"]),
    (Metric::BorrowingsNonCurrent, &["LongtermBorrowings"]),
    (
        Metric::BorrowingsCurrent,
        &["CurrentBorrowingsAndCurrentPortionOfNoncurrentBorrowings"],
    ),
    (Metric::Borrowings, &["Borrowings"]),
    (Metric::Deposits, &["DepositsFromCustomers"]),
    (
        Metric::CashFromOperations,
        &["CashFlowsFromUsedInOperatingActivities"],
    ),
    (Metric::SharesOutstanding, &["NumberOfSharesOutstanding"]),
    (
        Metric::AverageShares,
        &["AdjustedWeightedAverageShares", "WeightedAverageShares"],
    ),
];

/// Each figure with its tags, for a kind of company.
pub(super) fn tags(
    standard: AccountingStandard,
    kind: EntityKind,
) -> impl Iterator<Item = (Metric, &'static [&'static str])> {
    let (list, interest) = match standard {
        AccountingStandard::Ifrs => (IFRS, None),
        _ => {
            // For a bank, interest is what its business costs.
            let metric = match kind {
                EntityKind::Bank => Metric::InterestExpended,
                _ => Metric::FinanceCosts,
            };
            (US_GAAP, Some((metric, US_GAAP_INTEREST)))
        }
    };
    list.iter().copied().chain(interest)
}

/// What a company does, by the code of its industry.
pub(super) fn kind(industry: &str) -> EntityKind {
    match industry {
        // Commercial banks, savings banks and their holding companies.
        "6021" | "6022" | "6029" | "6035" | "6036" | "6712" => EntityKind::Bank,
        // Lenders without deposits, and brokers.
        "6111" | "6141" | "6153" | "6159" | "6162" | "6163" | "6172" | "6211" => EntityKind::Nbfc,
        "6798" => EntityKind::Reit,
        // Shells, trusts that hold coins or metals, and funds that lend, for
        // which the SEC states no industry.
        "6770" | "6221" | "6726" | "" => EntityKind::Fund,
        _ => EntityKind::General,
    }
}

/// How a filing is treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Form {
    /// Whether it reports on a whole year.
    pub yearly: bool,
    pub audited: Option<bool>,
}

/// The kinds of filings with results; others only repeat parts of them.
pub(super) fn form(code: &str) -> Option<Form> {
    let of = |yearly, audited| Some(Form { yearly, audited });
    match code.strip_suffix("/A").unwrap_or(code) {
        "10-K" | "10-KT" | "20-F" | "40-F" => of(true, Some(true)),
        "10-Q" | "10-QT" => of(false, Some(false)),
        "6-K" => of(false, None),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn brokers_and_trusts_are_no_ordinary_companies() {
        for (industry, wanted) in [
            ("3571", EntityKind::General),
            ("6022", EntityKind::Bank),
            ("6211", EntityKind::Nbfc),
            ("6798", EntityKind::Reit),
            ("6770", EntityKind::Fund),
            ("", EntityKind::Fund),
        ] {
            assert_eq!(kind(industry), wanted, "{industry}");
        }
    }

    #[test]
    fn each_figure_is_listed_once() {
        for (_, standard) in TAXONOMIES {
            for kind in [EntityKind::General, EntityKind::Bank] {
                let mut seen = HashSet::new();
                for (metric, names) in tags(standard, kind) {
                    assert!(seen.insert(metric), "{standard} lists {metric} twice");
                    assert!(!names.is_empty());
                }
            }
        }
    }
}
