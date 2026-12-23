use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::UnknownCode;

/// What a figure measures, which decides the unit and period it must have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricKind {
    /// Money earned or spent over a duration.
    Flow,
    /// Money at one date.
    Balance,
    /// Money per share over a duration.
    PerShare,
    /// The position at the end of a period, which filings print beside the
    /// income statement and so date with the whole period.
    EndOfPeriod,
    /// A number of shares at one date.
    Count,
    /// The average number of shares over a duration.
    AverageCount,
}

impl MetricKind {
    /// Whether the figure is a number of shares and not an amount of money.
    pub const fn is_count(self) -> bool {
        matches!(self, Self::Count | Self::AverageCount)
    }
}

macro_rules! metrics {
    ($($(#[$doc:meta])* $name:ident, $code:literal, $label:literal, $kind:ident;)*) => {
        /// The figures StockStar stores. The same metric means the same thing
        /// for every market; adapters map local tag names onto these.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "&'static str")]
        pub enum Metric { $($(#[$doc])* $name,)* }

        impl Metric {
            pub const ALL: &'static [Metric] = &[$(Metric::$name,)*];

            /// The stable name used in the database and in accuracy files.
            pub const fn code(self) -> &'static str {
                match self { $(Self::$name => $code,)* }
            }

            pub const fn label(self) -> &'static str {
                match self { $(Self::$name => $label,)* }
            }

            pub const fn kind(self) -> MetricKind {
                match self { $(Self::$name => MetricKind::$kind,)* }
            }
        }
    };
}

metrics! {
    Revenue, "revenue", "Revenue from operations", Flow;
    /// Banks report this in place of revenue from operations.
    InterestEarned, "interest_earned", "Interest earned", Flow;
    InterestExpended, "interest_expended", "Interest expended", Flow;
    OtherIncome, "other_income", "Other income", Flow;
    TotalIncome, "total_income", "Total income", Flow;
    FinanceCosts, "finance_costs", "Finance costs", Flow;
    Depreciation, "depreciation", "Depreciation and amortisation", Flow;
    TotalExpenses, "total_expenses", "Total expenses", Flow;
    /// Revenue less the cost of what was sold. Results in India leave it out.
    GrossProfit, "gross_profit", "Gross profit", Flow;
    OperatingProfit, "operating_profit", "Operating profit", Flow;
    ProfitBeforeTax, "profit_before_tax", "Profit before tax", Flow;
    TaxExpense, "tax_expense", "Tax expense", Flow;
    /// Includes the share that belongs to minority holders.
    NetProfit, "net_profit", "Net profit", Flow;
    NetProfitOwners, "net_profit_owners", "Net profit, owners of parent", Flow;
    NetProfitMinority, "net_profit_minority", "Net profit, minority holders", Flow;
    /// What is left for the ordinary shares after the dividends of preferred
    /// ones. Companies without preferred shares seldom state it.
    NetProfitOrdinary, "net_profit_ordinary", "Net profit, ordinary shareholders", Flow;
    BasicEps, "basic_eps", "Basic EPS", PerShare;
    DilutedEps, "diluted_eps", "Diluted EPS", PerShare;
    TotalAssets, "total_assets", "Total assets", Balance;
    /// Includes the share that belongs to minority holders.
    TotalEquity, "total_equity", "Total equity", Balance;
    EquityOwners, "equity_owners", "Equity, owners of parent", Balance;
    EquityMinority, "equity_minority", "Equity, minority holders", Balance;
    /// The part of the owners' equity that holders of preferred shares would get
    /// back before the others. Few companies have any.
    EquityPreferred, "equity_preferred", "Equity, preferred shareholders", Balance;
    TotalLiabilities, "total_liabilities", "Total liabilities", Balance;
    EquityAndLiabilities, "equity_and_liabilities", "Equity and liabilities", Balance;
    /// Banks report this in place of a single equity figure.
    ReservesAndSurplus, "reserves_and_surplus", "Reserves and surplus", Balance;
    BorrowingsNonCurrent, "borrowings_non_current", "Borrowings, non-current", Balance;
    BorrowingsCurrent, "borrowings_current", "Borrowings, current", Balance;
    /// All borrowings in one figure, for filings that do not split them in two.
    Borrowings, "borrowings", "Borrowings, all", Balance;
    Deposits, "deposits", "Deposits", Balance;
    Advances, "advances", "Advances", Balance;
    /// Loans on which payments have stopped (non-performing assets).
    GrossBadLoans, "gross_npa", "Gross NPA", EndOfPeriod;
    /// The same loans after the provisions made for them.
    NetBadLoans, "net_npa", "Net NPA", EndOfPeriod;
    /// Face value times the number of shares.
    PaidUpEquity, "paid_up_equity", "Paid-up equity share capital", EndOfPeriod;
    FaceValue, "face_value", "Face value per share", EndOfPeriod;
    CashFromOperations, "cash_from_operations", "Cash from operating activities", Flow;
    /// Counted on the day that the cover page of a filing names.
    SharesOutstanding, "shares_outstanding", "Number of shares", Count;
    /// Counts what options and the like would add.
    AverageShares, "average_shares", "Average number of shares, diluted", AverageCount;
    /// What the shares cost that are not held by insiders, as filed with the
    /// SEC once a year.
    PublicFloat, "public_float", "Market value of the public's shares", EndOfPeriod;
}

impl fmt::Display for Metric {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.code())
    }
}

impl FromStr for Metric {
    type Err = UnknownCode;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|m| m.code() == raw)
            .ok_or_else(|| UnknownCode::new("metric", raw))
    }
}

impl TryFrom<String> for Metric {
    type Error = UnknownCode;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<Metric> for &'static str {
    fn from(value: Metric) -> Self {
        value.code()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn codes_are_unique_and_round_trip() {
        let codes: HashSet<_> = Metric::ALL.iter().map(|m| m.code()).collect();
        assert_eq!(codes.len(), Metric::ALL.len());
        for metric in Metric::ALL {
            assert_eq!(metric.code().parse(), Ok(*metric));
        }
        assert!("revnue".parse::<Metric>().is_err());
    }
}
