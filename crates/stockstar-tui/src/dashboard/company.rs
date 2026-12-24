//! Everything the screens show about one company, read from the store at once.

use std::collections::BTreeSet;

use anyhow::Result;
use jiff::{Timestamp, civil::Date};
use rust_decimal::Decimal;
use stockstar_core::{
    Basis, Currency, DailyBar, Listing, Market, Metric, Period, PeriodLength, StoredFigure,
    rating::{Assessment, Verdict, since_last_jump},
};
use stockstar_store::{CompanySummary, PriceHistory, Store, StoredFiling, StoredResults};

pub use super::charts::Point;
use super::charts::points;
use crate::{
    commands::{
        rate::rate,
        results::{FromService, from_service, pages, quarters},
        shares::listing_of,
        show::figures_in_force,
    },
    sync::is_stale,
};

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
    /// The data service that the figures are from, if they are not from
    /// filings.
    pub service: Option<StoredResults>,
    /// How a company in India gets its results from the data service.
    pub from_service: FromService,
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

/// The results of one full year.
pub struct Year {
    pub period: Period,
    pub sales: Option<Decimal>,
    pub profit: Option<Decimal>,
    pub earnings_per_share: Option<Decimal>,
    /// Whether they are the diluted or the basic ones.
    pub is_diluted: bool,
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
        let (basis, figures, service) = match found {
            Some(found) => (Some(found.basis), found.figures, found.service),
            None => (None, Vec::new(), None),
        };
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
            service,
            from_service: from_service(store, &listing, now)?,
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

    pub fn has_stars(&self) -> bool {
        let verdict = self.assessment.as_ref().map(|found| &found.verdict);
        matches!(verdict, Some(Verdict::Rated { .. }))
    }

    /// The currency of the books. A number of shares has none.
    pub fn currency(&self) -> Option<Currency> {
        let mut amounts = self.figures.iter().map(|stored| &stored.figure);
        let amount = amounts.find(|figure| !figure.metric.kind().is_count())?;
        Some(amount.currency)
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
        let earnings = find(&[Metric::DilutedEps, Metric::BasicEps]);
        let Some(first) = sales.or(profit) else {
            continue;
        };
        found.push(Year {
            period,
            currency: first.currency,
            sales: sales.map(|figure| figure.value),
            profit: profit.map(|figure| figure.value),
            earnings_per_share: earnings.map(|figure| figure.value),
            is_diluted: earnings.is_none_or(|figure| figure.metric == Metric::DilutedEps),
        });
    }
    found.reverse();
    found
}
