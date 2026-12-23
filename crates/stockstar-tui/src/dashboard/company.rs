//! Everything the screens show about one company, read from the store at once.

use std::collections::BTreeSet;

use anyhow::Result;
use jiff::{Timestamp, civil::Date};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use stockstar_core::{
    Basis, Currency, DailyBar, Listing, Market, Metric, Period, PeriodLength, StoredFigure,
    rating::{Assessment, since_last_jump},
};
use stockstar_store::{CompanySummary, PriceHistory, Store, StoredFiling};

use crate::{
    commands::{
        rate::rate,
        results::{pages, quarters},
        shares::listing_of,
        show::figures_in_force,
    },
    sync::is_stale,
};

/// How many closing prices the long average covers.
const AVERAGE_DAYS: usize = 200;
/// How many years of results are drawn.
const YEARS: usize = 5;

pub struct Company {
    pub summary: CompanySummary,
    pub listing: Listing,
    /// The basis of the figures and the rating.
    pub basis: Option<Basis>,
    /// Whether there are figures on the other basis too.
    pub has_other_basis: bool,
    pub figures: Vec<StoredFigure>,
    pub assessment: Option<Assessment>,
    pub history: Option<PriceHistory>,
    /// Whether later prices should be there.
    pub is_stale: bool,
    /// The daily prices since the last jump, oldest first, on one scale.
    pub bars: Vec<DailyBar>,
    pub jump: Option<Date>,
    pub points: Vec<Point>,
    pub filings: Vec<StoredFiling>,
    /// The quarters that a rating needs, with the basis and the day of the
    /// filing if it is stored.
    pub quarters: Vec<(Date, Option<(Basis, Date)>)>,
    /// Where the missing ones are.
    pub pages: Vec<(String, String)>,
    pub years: Vec<Year>,
}

/// One day of the charts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub close: f64,
    /// Over 200 days, once there are as many.
    pub average: Option<f64>,
    /// The change from the highest close so far, in percent.
    pub fall: f64,
}

/// The results of one full year.
pub struct Year {
    pub period: Period,
    pub sales: Option<Decimal>,
    pub profit: Option<Decimal>,
    pub earnings_per_share: Option<Decimal>,
    pub currency: Currency,
}

impl Company {
    pub fn load(
        store: &Store,
        summary: CompanySummary,
        basis: Option<Basis>,
        now: Timestamp,
    ) -> Result<Self> {
        let share = &summary.share;
        let market = share.market();
        let listing = listing_of(store, &summary)?;
        let found = figures_in_force(store, &summary, basis, None)?;
        let (basis, figures) = found.unzip();
        let figures = figures.unwrap_or_default();
        let other = match basis {
            Some(Basis::Consolidated) => Some(Basis::Standalone),
            Some(Basis::Standalone) => Some(Basis::Consolidated),
            None => None,
        };
        let has_other_basis = match other {
            Some(other) => !store.figures(share, other, None)?.is_empty(),
            None => false,
        };
        let assessment = rate(store, &summary, basis, now)?.map(|(_, assessment)| assessment);
        let history = store.price_history(share)?;
        let prices = store.prices_since(share, Date::MIN)?;
        let (bars, jump) = since_last_jump(&prices, market);
        let bars = bars.to_vec();
        let filings = store.filings(share)?;
        let (needed, pages) = match market {
            Market::India => {
                let needed = quarters(&filings, now);
                let pages = pages(&listing, &needed);
                let known = |filing: &StoredFiling| (filing.basis, filing.filed.date);
                let needed = needed.into_iter();
                let needed = needed.map(|(end, stored)| (end, stored.map(known)));
                (needed.collect(), pages)
            }
            Market::UnitedStates => (Vec::new(), Vec::new()),
        };
        Ok(Self {
            is_stale: history.as_ref().is_some_and(|h| is_stale(market, h, now)),
            points: points(&bars),
            years: years(&figures),
            quarters: needed,
            summary,
            listing,
            basis,
            has_other_basis,
            figures,
            assessment,
            history,
            bars,
            jump,
            filings,
            pages,
        })
    }

    pub fn market(&self) -> Market {
        self.summary.share.market()
    }

    pub fn name(&self) -> &str {
        &self.summary.name
    }

    /// The change of the last close from the one before, in percent.
    pub fn day_change(&self) -> Option<Decimal> {
        let [.., before, last] = &self.bars[..] else {
            return None;
        };
        percent_change(before.close, last.close)
    }
}

pub fn percent_change(before: Decimal, now: Decimal) -> Option<Decimal> {
    let ratio = now.checked_div(before)? - Decimal::ONE;
    ratio.checked_mul(Decimal::ONE_HUNDRED)
}

fn points(bars: &[DailyBar]) -> Vec<Point> {
    let closes: Vec<f64> = bars
        .iter()
        .map(|b| b.close.to_f64().unwrap_or(0.0))
        .collect();
    let mut points = Vec::with_capacity(closes.len());
    let (mut sum, mut peak) = (0.0, f64::MIN);
    for (index, &close) in closes.iter().enumerate() {
        sum += close;
        if let Some(gone) = index.checked_sub(AVERAGE_DAYS) {
            sum -= closes[gone];
        }
        peak = close.max(peak);
        points.push(Point {
            close,
            average: (index + 1 >= AVERAGE_DAYS).then_some(sum / AVERAGE_DAYS as f64),
            fall: if peak > 0.0 {
                (close / peak - 1.0) * 100.0
            } else {
                0.0
            },
        });
    }
    points
}

/// The latest full years with a stored profit or revenue, oldest first.
fn years(figures: &[StoredFigure]) -> Vec<Year> {
    let periods = figures.iter().map(|stored| stored.figure.period);
    let full = periods.filter(|period| period.length() == Some(PeriodLength::Year));
    let mut ends = BTreeSet::new();
    let mut found: Vec<Year> = Vec::new();
    let mut periods: Vec<Period> = full.collect();
    periods.sort_by_key(|period| std::cmp::Reverse(period.end()));
    for period in periods {
        if found.len() == YEARS || !ends.insert(period.end()) {
            continue;
        }
        let find = |metrics: &[Metric]| {
            metrics.iter().find_map(|metric| {
                let mut figures = figures.iter().map(|stored| &stored.figure);
                figures.find(|figure| figure.metric == *metric && figure.period == period)
            })
        };
        let sales = find(&[Metric::Revenue, Metric::InterestEarned]);
        let profit = find(&[Metric::NetProfitOwners, Metric::NetProfit]);
        let Some(first) = sales.or(profit) else {
            continue;
        };
        found.push(Year {
            period,
            currency: first.currency,
            sales: sales.map(|figure| figure.value),
            profit: profit.map(|figure| figure.value),
            earnings_per_share: find(&[Metric::DilutedEps]).map(|figure| figure.value),
        });
    }
    found.reverse();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_average_starts_after_enough_days() {
        let day = |index: i32| DailyBar {
            day: Date::constant(2025, 1, 1).saturating_add(jiff::ToSpan::days(index)),
            open: Decimal::from(index + 1),
            high: Decimal::from(index + 1),
            low: Decimal::from(index + 1),
            close: Decimal::from(index + 1),
            volume: 1,
        };
        let mut bars: Vec<DailyBar> = (0..201).map(day).collect();
        bars[200].close = Decimal::from(100);
        let points = points(&bars);
        assert_eq!(points[198].average, None);
        // From 1 to 200, and then from 2 to 200 with a 100 at the end.
        assert_eq!(points[199].average, Some(100.5));
        assert_eq!(points[200].average, Some(100.995));
        assert_eq!((points[199].fall, points[200].fall), (0.0, -50.0));
    }
}
