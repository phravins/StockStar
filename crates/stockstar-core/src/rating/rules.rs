use rust_decimal::Decimal;

use super::measure::Measure::{self, *};
use crate::EntityKind;

/// The four parts of the rating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Factor {
    Performance,
    Risk,
    Valuation,
    Trend,
}

impl Factor {
    /// The share of the rating, in percent.
    pub const fn weight(self) -> u8 {
        match self {
            Self::Performance => 35,
            Self::Risk => 25,
            Self::Valuation | Self::Trend => 20,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Performance => "Performance",
            Self::Risk => "Losses and risk",
            Self::Valuation => "Valuation",
            Self::Trend => "Price trend",
        }
    }
}

/// The values that earn 2, 3, 4 and 5 points, in hundredths. Anything worse
/// than the first earns 1 point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Steps {
    /// More is better.
    AtLeast([i64; 4]),
    /// Less is better.
    AtMost([i64; 4]),
}
use Steps::{AtLeast, AtMost};

impl Steps {
    pub fn points(self, value: Decimal) -> u8 {
        let met = |step: &i64| {
            let step = Decimal::new(*step, 2);
            match self {
                AtLeast(_) => value >= step,
                AtMost(_) => value <= step,
            }
        };
        let (AtLeast(steps) | AtMost(steps)) = self;
        steps
            .iter()
            .fold(1, |points, step| points + u8::from(met(step)))
    }
}

type Rules = &'static [(Measure, Steps)];

const GROWING_REVENUE: (Measure, Steps) = (RevenueGrowth, AtLeast([0, 5_00, 10_00, 15_00]));
const GROWING_PROFIT: (Measure, Steps) = (ProfitGrowth, AtLeast([0, 5_00, 10_00, 20_00]));
const HIGH_RETURN: (Measure, Steps) = (ReturnOnEquity, AtLeast([5_00, 10_00, 15_00, 20_00]));

const PERFORMANCE: Rules = &[
    GROWING_REVENUE,
    GROWING_PROFIT,
    HIGH_RETURN,
    // Most of the profit has to arrive as cash.
    (CashBehindProfit, AtLeast([5000, 8000, 10000, 12000])),
];
/// The cash of a lender goes out as loans, so it says nothing about its profit.
const LENDER_PERFORMANCE: Rules = &[GROWING_REVENUE, GROWING_PROFIT, HIGH_RETURN];
const TREND: Rules = &[
    (AboveAverage, AtLeast([-10_00, 0, 5_00, 15_00])),
    (YearReturn, AtLeast([-20_00, 0, 10_00, 25_00])),
];
const NO_LOSS_YEARS: (Measure, Steps) = (LossYears, AtMost([2_00, 1_00, 0, 0]));
const SMALL_FALL: (Measure, Steps) = (LargestFall, AtMost([60_00, 45_00, 35_00, 25_00]));

/// Lenders are bought for their book value more than for growth.
const LENDER_VALUATION: Rules = &[
    (PriceToEarnings, AtMost([40_00, 25_00, 15_00, 10_00])),
    (PriceToBook, AtMost([5_00, 3_00, 2_00, 1_00])),
];

const COMPANY: [(Factor, Rules); 4] = [
    (Factor::Performance, PERFORMANCE),
    (
        Factor::Risk,
        &[
            NO_LOSS_YEARS,
            (DebtToEquity, AtMost([2_00, 1_00, 50, 25])),
            SMALL_FALL,
        ],
    ),
    (
        Factor::Valuation,
        &[
            (PriceToEarnings, AtMost([50_00, 30_00, 20_00, 12_00])),
            (PriceToBook, AtMost([8_00, 4_00, 2_00, 1_00])),
        ],
    ),
    (Factor::Trend, TREND),
];

/// Borrowing is a bank's trade, so its bad loans are judged in place of its
/// debt. From 6% of net NPA on, the Reserve Bank steps in.
const BANK: [(Factor, Rules); 4] = [
    (Factor::Performance, LENDER_PERFORMANCE),
    (
        Factor::Risk,
        &[
            NO_LOSS_YEARS,
            (NetBadLoans, AtMost([6_00, 3_00, 1_00, 50])),
            SMALL_FALL,
        ],
    ),
    (Factor::Valuation, LENDER_VALUATION),
    (Factor::Trend, TREND),
];

/// Results of other lenders do not state bad loans, so the cushion of own money
/// under the loans is judged.
const NBFC: [(Factor, Rules); 4] = [
    (Factor::Performance, LENDER_PERFORMANCE),
    (
        Factor::Risk,
        &[
            NO_LOSS_YEARS,
            (EquityToAssets, AtLeast([8_00, 11_00, 15_00, 20_00])),
            SMALL_FALL,
        ],
    ),
    (Factor::Valuation, LENDER_VALUATION),
    (Factor::Trend, TREND),
];

/// The rules for a kind of company, or why there are none.
pub(super) const fn rulebook(
    kind: EntityKind,
) -> Result<&'static [(Factor, Rules); 4], &'static str> {
    match kind {
        EntityKind::General => Ok(&COMPANY),
        EntityKind::Bank => Ok(&BANK),
        EntityKind::Nbfc => Ok(&NBFC),
        EntityKind::Reit => Err(
            "Property trusts are not rated: they write off their buildings every year, so the \
             profit does not show what they earn",
        ),
        EntityKind::Fund => Err(
            "Funds and shell companies are not rated: they have no business whose results could \
             be judged",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rulebooks_are_sound() {
        let rated = EntityKind::ALL
            .iter()
            .filter_map(|kind| rulebook(*kind).ok());
        assert_eq!(rated.clone().count(), 3);
        for rules in rated {
            let weights = rules.iter().map(|(f, _)| u32::from(f.weight()));
            assert_eq!(weights.sum::<u32>(), 100);
            // A part never consists of measures that may all be missing.
            let needed = |(_, rules): &(Factor, Rules)| {
                rules.iter().any(|(measure, _)| !measure.may_be_missing())
            };
            assert!(rules.iter().all(needed));
            for (measure, steps) in rules.iter().flat_map(|(_, rules)| *rules) {
                let in_order = match steps {
                    AtLeast(steps) => steps.is_sorted(),
                    AtMost(steps) => steps.iter().rev().is_sorted(),
                };
                assert!(in_order, "{measure:?}");
            }
        }
    }

    #[test]
    fn a_value_on_a_step_earns_its_points() {
        let points = |steps: Steps, value: &str| steps.points(value.parse().unwrap());
        let growth = AtLeast([0, 5_00, 10_00, 15_00]);
        let cases = [("-0.01", 1), ("0", 2), ("9.99", 3), ("10", 4), ("400", 5)];
        for (value, expected) in cases {
            assert_eq!(points(growth, value), expected, "{value}");
        }
        let losses = NO_LOSS_YEARS.1;
        for (value, expected) in [("0", 5), ("1", 3), ("2", 2), ("3", 1)] {
            assert_eq!(points(losses, value), expected, "{value}");
        }
    }
}
