use rust_decimal::Decimal;

use super::{
    Score,
    facts::{Amount, Facts, Found, fits},
    rules::Steps,
};
use crate::{Metric, Period, StoredFigure};

/// How many closing prices the long average covers.
const AVERAGE_DAYS: usize = 200;

/// Something that is measured and given points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    RevenueGrowth,
    ProfitGrowth,
    ReturnOnEquity,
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
            Self::RevenueGrowth => "Revenue growth",
            Self::ProfitGrowth => "Profit growth",
            Self::ReturnOnEquity => "Return on equity",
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
                part_of_equity(self.profit(year)?.into(), self.equity(year.end())?, percent)
            }
            Measure::LossYears => self.loss_years(),
            Measure::DebtToEquity => self.debt_to_equity(),
            Measure::NetBadLoans => self.net_bad_loans(),
            Measure::EquityToAssets => {
                let day = self.latest_year()?.end();
                let assets = self.figure(Metric::TotalAssets, Period::Instant(day))?;
                let share = self.equity(day)?.with(assets.into(), percent)?;
                Ok(Traced::new(Reading::Value(share.value), share.from))
            }
            Measure::LargestFall => self.largest_fall(),
            Measure::PriceToEarnings => {
                let profit = Amount::from(self.profit(self.latest_year()?)?);
                self.price_to(profit, NO_PROFIT)
            }
            Measure::PriceToBook => {
                let equity = self.equity(self.latest_year()?.end())?;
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
        let (latest, previous) = self.last_two_years()?;
        let (now, before) = (self.sales(latest)?, self.sales(previous)?);
        if before.figure.value <= Decimal::ZERO {
            return Err(format!(
                "{}: there was no revenue to compare with",
                previous.title()
            ));
        }
        let change = fits(growth(now.figure.value, before.figure.value))?;
        Ok(Traced::new(Reading::Value(change), vec![now, before]))
    }

    fn profit_growth(&self) -> Found<Traced<'a>> {
        let (latest, previous) = self.last_two_years()?;
        let (now, before) = (self.profit(latest)?, self.profit(previous)?);
        let had_profit = |stored: &StoredFigure| stored.figure.value > Decimal::ZERO;
        // Growth from a loss has no percentage.
        let reading = match (had_profit(before), had_profit(now)) {
            (true, _) => Reading::Value(fits(growth(now.figure.value, before.figure.value))?),
            (false, true) => Reading::Settled {
                points: 3,
                because: "back to a profit after a year without one",
            },
            (false, false) => Reading::Settled {
                points: 1,
                because: "no profit in either year",
            },
        };
        Ok(Traced::new(reading, vec![now, before]))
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
        let at_end = Period::Instant(day);
        let long = Amount::from(self.figure(Metric::BorrowingsNonCurrent, at_end)?);
        let short = self.figure(Metric::BorrowingsCurrent, at_end)?;
        let debt = long.with(short.into(), Decimal::checked_add)?;
        part_of_equity(debt, self.equity(day)?, Decimal::checked_div)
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
