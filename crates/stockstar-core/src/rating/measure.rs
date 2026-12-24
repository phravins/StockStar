use jiff::civil::Date;
use rust_decimal::Decimal;

use super::{
    Score,
    facts::{Amount, Facts, Found, MIN_YEARS, fits},
    rules::Steps,
};
use crate::{Market, Metric, Period, StoredFigure};

/// How many closing prices the long average covers.
const AVERAGE_DAYS: usize = 200;

/// Something that is measured and given points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    RevenueGrowth,
    ProfitGrowth,
    ReturnOnEquity,
    CashBehindProfit,
    LossYears,
    DebtToEquity,
    NetBadLoans,
    EquityToAssets,
    LargestFall,
    PriceToEarnings,
    PriceToBook,
    AboveAverage,
    YearReturn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Percent,
    Times,
    Years,
}

impl Measure {
    pub const fn label(self) -> &'static str {
        match self {
            Self::RevenueGrowth => "Revenue growth a year",
            Self::ProfitGrowth => "Profit growth a year",
            Self::ReturnOnEquity => "Return on equity",
            Self::CashBehindProfit => "Cash behind the profit",
            Self::LossYears => "Years with a loss",
            Self::DebtToEquity => "Debt to equity",
            Self::NetBadLoans => "Net NPA",
            Self::EquityToAssets => "Equity to assets",
            Self::LargestFall => "Largest price fall",
            Self::PriceToEarnings => "P/E",
            Self::PriceToBook => "P/B",
            Self::AboveAverage => "Against 200-day average",
            Self::YearReturn => "One-year return",
        }
    }

    /// Whether a rating is given without it when the filings do not state it. It
    /// is then named as left out.
    pub const fn may_be_missing(self) -> bool {
        matches!(
            self,
            Self::CashBehindProfit | Self::DebtToEquity | Self::NetBadLoans
        )
    }

    pub const fn unit(self) -> Unit {
        match self {
            Self::LossYears => Unit::Years,
            Self::DebtToEquity | Self::PriceToEarnings | Self::PriceToBook => Unit::Times,
            _ => Unit::Percent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Value(Decimal),
    /// All figures are known but give no ratio, so a fixed rule decides.
    Settled {
        points: u8,
        because: &'static str,
    },
}

const NO_EQUITY: Reading = Reading::Settled {
    points: 1,
    because: "the company owes more than it owns",
};
const NO_PROFIT: Reading = Reading::Settled {
    points: 1,
    because: "there was no profit",
};
const HARDLY_OWES: Reading = Reading::Settled {
    points: 5,
    because: "all it owes is less than a quarter of its equity",
};

/// A reading with its sources.
struct Traced<'a> {
    reading: Reading,
    figures: Vec<&'a StoredFigure>,
    closes: Vec<&'a crate::DailyBar>,
}

impl<'a> Traced<'a> {
    fn new(reading: Reading, figures: Vec<&'a StoredFigure>) -> Self {
        Self {
            reading,
            figures,
            closes: Vec::new(),
        }
    }

    fn prices(value: Decimal, closes: Vec<&'a crate::DailyBar>) -> Self {
        Self {
            reading: Reading::Value(value),
            figures: Vec::new(),
            closes,
        }
    }
}

impl<'a> Facts<'a> {
    pub fn score(&self, measure: Measure, steps: Steps) -> Found<Score> {
        let traced = self.read(measure)?;
        Ok(Score {
            measure,
            reading: traced.reading,
            points: match traced.reading {
                Reading::Value(value) => steps.points(value),
                Reading::Settled { points, .. } => points,
            },
            figures: traced.figures.into_iter().cloned().collect(),
            closes: traced.closes.iter().map(|b| (b.day, b.close)).collect(),
        })
    }

    fn read(&self, measure: Measure) -> Found<Traced<'a>> {
        match measure {
            Measure::RevenueGrowth => self.revenue_growth(),
            Measure::ProfitGrowth => self.profit_growth(),
            Measure::ReturnOnEquity => {
                let year = self.latest_year()?;
                let profit = self.profit_on_equity(year)?;
                part_of_equity(profit.into(), self.equity(year.end())?, percent)
            }
            Measure::CashBehindProfit => self.cash_behind_profit(),
            Measure::LossYears => self.loss_years(),
            Measure::DebtToEquity => self.debt_to_equity(),
            Measure::NetBadLoans => self.net_bad_loans(),
            Measure::EquityToAssets => {
                let day = self.latest_year()?.end();
                if let Some(service) = self.evidence.service {
                    return Err(format!(
                        "The total assets that {} gives are not exact, so the equity cannot be set \
                         against them; this needs the results that the company has filed",
                        service.name
                    ));
                }
                let assets = self.figure(Metric::TotalAssets, Period::Instant(day))?;
                let share = self.equity(day)?.with(assets.into(), percent)?;
                Ok(Traced::new(Reading::Value(share.value), share.from))
            }
            Measure::LargestFall => self.largest_fall(),
            Measure::PriceToEarnings => {
                let year = self.latest_year()?;
                if self.is_collected() {
                    return self.price_to_earnings_per_share(year);
                }
                self.price_to(self.profit_for_shares()?.into(), NO_PROFIT)
            }
            Measure::PriceToBook => {
                let day = self.latest_year()?.end();
                let mut equity = self.equity(day)?;
                // The price is the one of ordinary shares.
                if let Ok(preferred) = self.figure(Metric::EquityPreferred, Period::Instant(day)) {
                    equity = equity.with(preferred.into(), Decimal::checked_sub)?;
                }
                self.price_to(equity, NO_EQUITY)
            }
            Measure::AboveAverage => self.above_average(),
            Measure::YearReturn => {
                let (last, before) = self.year_of_prices()?;
                let gain = fits(growth(last.close, before.close))?;
                Ok(Traced::prices(gain, vec![last, before]))
            }
        }
    }

    fn revenue_growth(&self) -> Found<Traced<'a>> {
        self.last_two_years()?;
        // One kind of revenue has to be there for all the years.
        let metrics = self.sales_metrics().iter();
        let mut rows = metrics.map(|metric| self.comparable(|year| self.figure(*metric, year)));
        let first = rows.next().unwrap_or_else(|| Err(String::new()));
        let row = first.or_else(|missing| rows.find_map(Result::ok).ok_or(missing))?;
        let (now, before) = (row[0], row[row.len() - 1]);
        if before.figure.value <= Decimal::ZERO || now.figure.value < Decimal::ZERO {
            return Err(format!(
                "{}: there was no revenue to compare with",
                before.figure.period.title()
            ));
        }
        let change = yearly_growth(now.figure.value, before.figure.value, row.len() - 1);
        Ok(Traced::new(
            Reading::Value(fits(change)?),
            vec![now, before],
        ))
    }

    fn profit_growth(&self) -> Found<Traced<'a>> {
        let row = self.comparable(|year| self.profit(year))?;
        let (now, before) = (row[0], row[row.len() - 1]);
        let had_profit = |stored: &StoredFigure| stored.figure.value > Decimal::ZERO;
        // Growth from a loss or to one has no percentage.
        let reading = match (had_profit(before), had_profit(now)) {
            (true, true) => {
                let change = yearly_growth(now.figure.value, before.figure.value, row.len() - 1);
                Reading::Value(fits(change)?)
            }
            (false, true) => Reading::Settled {
                points: 3,
                because: "back to a profit after a year without one",
            },
            (true, false) => Reading::Settled {
                points: 1,
                because: "the profit is gone",
            },
            (false, false) => Reading::Settled {
                points: 1,
                because: "no profit in either year",
            },
        };
        Ok(Traced::new(reading, vec![now, before]))
    }

    /// What came in as cash for each 100 of profit, over all the years. One year
    /// alone says little, as customers pay late or early.
    fn cash_behind_profit(&self) -> Found<Traced<'a>> {
        self.latest_year()?;
        let mut cash = Decimal::ZERO;
        let mut profit = Decimal::ZERO;
        let mut from = Vec::new();
        for (index, year) in self.years.iter().enumerate() {
            let came_in = match self.figure(Metric::CashFromOperations, *year) {
                Err(_) if index >= MIN_YEARS => break,
                found => found?,
            };
            // The cash is the one of the whole group, so the profit is too.
            let earned = self
                .figure(Metric::NetProfit, *year)
                .or_else(|_| self.profit(*year))?;
            cash = fits(cash.checked_add(came_in.figure.value))?;
            profit = fits(profit.checked_add(earned.figure.value))?;
            from.extend([came_in, earned]);
        }
        let reading = match (profit > Decimal::ZERO, cash > Decimal::ZERO) {
            (true, _) => Reading::Value(fits(percent(cash, profit))?),
            (false, true) => Reading::Settled {
                points: 3,
                because: "cash came in, but there was no profit over the years",
            },
            (false, false) => Reading::Settled {
                points: 1,
                because: "neither profit nor cash came in over the years",
            },
        };
        Ok(Traced::new(reading, from))
    }

    fn loss_years(&self) -> Found<Traced<'a>> {
        self.latest_year()?;
        let profits = self.years.iter().map(|year| self.profit(*year));
        let profits = profits.collect::<Found<Vec<_>>>()?;
        let losses = profits.iter().filter(|p| p.figure.value < Decimal::ZERO);
        let count = Decimal::from(losses.count());
        Ok(Traced::new(Reading::Value(count), profits))
    }

    fn debt_to_equity(&self) -> Found<Traced<'a>> {
        let day = self.latest_year()?.end();
        let equity = self.equity(day)?;
        let debt = match self.debt(day) {
            Ok(debt) => debt,
            Err(missing) => return self.hardly_owes(day, equity).ok_or(missing),
        };
        part_of_equity(debt, equity, Decimal::checked_div)
    }

    fn debt(&self, day: Date) -> Found<Amount<'a>> {
        let day = Period::Instant(day);
        if let Ok(all) = self.figure(Metric::Borrowings, day) {
            return Ok(all.into());
        }
        if self.market() == Market::UnitedStates {
            return Err(format!(
                "{}: the filing does not state all borrowings in a way that can be added up",
                day.title()
            ));
        }
        let long = Amount::from(self.figure(Metric::BorrowingsNonCurrent, day)?);
        let short = self.figure(Metric::BorrowingsCurrent, day)?;
        long.with(short.into(), Decimal::checked_add)
    }

    /// Debt is a part of all that a company owes. If even that is little, the
    /// answer is known without the debt itself.
    fn hardly_owes(&self, day: Date, equity: Amount<'a>) -> Option<Traced<'a>> {
        let owed = self.figure(Metric::TotalLiabilities, Period::Instant(day));
        let part = Amount::from(owed.ok()?).with(equity, Decimal::checked_div);
        let part = part.ok()?;
        let is_little = (Decimal::ZERO..=Decimal::new(25, 2)).contains(&part.value);
        is_little.then(|| Traced::new(HARDLY_OWES, part.from))
    }

    /// Worked out from amounts, as the Reserve Bank defines it, because it is
    /// easy to file a percentage on the wrong scale.
    fn net_bad_loans(&self) -> Found<Traced<'a>> {
        let day = Period::Instant(self.latest_year()?.end());
        let gross = self.figure(Metric::GrossBadLoans, day)?;
        let net = self.figure(Metric::NetBadLoans, day)?;
        let advances = self.figure(Metric::Advances, day)?;
        let share = Amount::from(net).with(advances.into(), percent)?;
        let gross_share = fits(percent(gross.figure.value, advances.figure.value))?;
        // Every bank has some bad loans. A zero is a field that was left empty,
        // and a tiny number is a percentage filed as an amount.
        let believable = gross_share >= Decimal::new(1, 2)
            && (Decimal::ZERO..=gross_share).contains(&share.value);
        if !believable {
            return Err(format!("{}: the NPA amounts cannot be right", day.title()));
        }
        Ok(Traced::new(Reading::Value(share.value), share.from))
    }

    fn largest_fall(&self) -> Found<Traced<'a>> {
        self.year_of_prices()?;
        let mut peak = self.last_bar()?;
        let mut worst = (Decimal::ZERO, peak, peak);
        for (index, bar) in self.bars.iter().enumerate() {
            if index == 0 || bar.close > peak.close {
                peak = bar;
            }
            let fall = -fits(growth(bar.close, peak.close))?;
            if fall > worst.0 {
                worst = (fall, peak, bar);
            }
        }
        let (fall, from, to) = worst;
        Ok(Traced::prices(fall, vec![from, to]))
    }

    fn price_to(&self, amount: Amount<'a>, without: Reading) -> Found<Traced<'a>> {
        let (value, last) = self.market_value()?;
        let mut traced = if amount.value <= Decimal::ZERO {
            Traced::new(without, amount.from)
        } else {
            let times = value.with(amount, Decimal::checked_div)?;
            Traced::new(Reading::Value(times.value), times.from)
        };
        traced.closes = vec![last];
        Ok(traced)
    }

    /// For results that do not state the profit of the owners. The earnings per
    /// share are there only if the number of shares is still about the same.
    fn price_to_earnings_per_share(&self, year: Period) -> Found<Traced<'a>> {
        let last = self.last_bar()?;
        let per_share = self.figure(Metric::BasicEps, year)?;
        let mut traced = match per_share.figure.value {
            value if value <= Decimal::ZERO => Traced::new(NO_PROFIT, vec![per_share]),
            value => {
                let times = fits(last.close.checked_div(value))?;
                Traced::new(Reading::Value(times), vec![per_share])
            }
        };
        traced.closes = vec![last];
        Ok(traced)
    }

    fn above_average(&self) -> Found<Traced<'a>> {
        self.year_of_prices()?;
        let last = self.last_bar()?;
        let start = self.bars.len().checked_sub(AVERAGE_DAYS).ok_or_else(|| {
            let days = self.bars.len();
            format!("{AVERAGE_DAYS} days of prices are needed; {days} are stored")
        })?;
        let sum = self.bars[start..]
            .iter()
            .try_fold(Decimal::ZERO, |sum, bar| sum.checked_add(bar.close));
        let average = fits(sum)? / Decimal::from(AVERAGE_DAYS);
        Ok(Traced::prices(
            fits(growth(last.close, average))?,
            vec![last],
        ))
    }
}

fn part_of_equity<'a>(
    amount: Amount<'a>,
    equity: Amount<'a>,
    ratio: fn(Decimal, Decimal) -> Option<Decimal>,
) -> Found<Traced<'a>> {
    if equity.value <= Decimal::ZERO {
        return Ok(Traced::new(NO_EQUITY, equity.from));
    }
    let share = amount.with(equity, ratio)?;
    Ok(Traced::new(Reading::Value(share.value), share.from))
}

pub(super) fn percent(part: Decimal, whole: Decimal) -> Option<Decimal> {
    part.checked_div(whole)?.checked_mul(Decimal::ONE_HUNDRED)
}

/// The change from `before` to `now` in percent.
fn growth(now: Decimal, before: Decimal) -> Option<Decimal> {
    percent(now, before)?.checked_sub(Decimal::ONE_HUNDRED)
}

/// The change in percent that gives the whole change when it happens every year.
/// Both amounts have to be above zero, or `now` zero.
fn yearly_growth(now: Decimal, before: Decimal, years: usize) -> Option<Decimal> {
    let a_year = root(now.checked_div(before)?, years)?;
    let change = a_year.checked_sub(Decimal::ONE)?;
    change.checked_mul(Decimal::ONE_HUNDRED)
}

/// The number that gives `value` when it is multiplied with itself so many
/// times, found with Newton's method.
fn root(value: Decimal, times: usize) -> Option<Decimal> {
    if times <= 1 || value.is_zero() {
        return Some(value);
    }
    let count = Decimal::from(times);
    let mut guess = value.max(Decimal::ONE);
    // Far more steps than the largest number needs.
    for _ in 0..500 {
        let mut below = Decimal::ONE;
        for _ in 1..times {
            below = below.checked_mul(guess)?;
        }
        let next = guess
            .checked_mul(count - Decimal::ONE)?
            .checked_add(value.checked_div(below)?)?
            .checked_div(count)?;
        if (next - guess).abs() < Decimal::new(1, 12) {
            return Some(next);
        }
        guess = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn growth_a_year_gives_the_whole_growth() {
        let cases = [
            ("121", "100", 2, "10"),
            ("133.1", "100", 3, "10"),
            ("16", "1", 4, "100"),
            ("50", "100", 1, "-50"),
            ("1", "16", 4, "-50"),
            ("0", "100", 3, "-100"),
            ("100", "100", 4, "0"),
        ];
        for (now, before, years, expected) in cases {
            let [now, before] = [now, before].map(|raw| raw.parse().unwrap());
            let found = yearly_growth(now, before, years).unwrap();
            assert_eq!(found.round_dp(6).normalize().to_string(), expected);
        }
        // Numbers that no company has end without a panic.
        for value in [Decimal::MAX, Decimal::new(1, 28)] {
            for years in 1..5 {
                let _ = yearly_growth(value, Decimal::ONE, years);
            }
        }
    }
}
