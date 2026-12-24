use std::collections::BTreeSet;

use jiff::{ToSpan, civil::Date};
use rust_decimal::Decimal;

use super::Measure;
use crate::{
    AccountingStandard, Basis, Currency, DailyBar, DollarRate, EntityKind, Market, Metric,
    NewerFiling, Period, PeriodLength, StoredFigure,
};

/// Everything the rating may look at for one company.
#[derive(Debug, Clone, Copy)]
pub struct Evidence<'a> {
    pub kind: EntityKind,
    /// The basis of all the figures.
    pub basis: Basis,
    pub figures: &'a [StoredFigure],
    /// Daily prices of the last [`YEARS`] years, oldest first.
    pub prices: &'a [DailyBar],
    /// Up to when prices have been asked for.
    pub prices_to: Option<Date>,
    /// When past prices were found to be on a new scale, as after a bonus.
    pub rescaled_on: Option<Date>,
    /// Today in India.
    pub today: Date,
    /// Set for a share that is listed in the United States.
    pub us: Option<UsShare<'a>>,
    /// Set when the figures are not from filings but from a data service.
    pub service: Option<Service>,
}

/// What a data service said about a company besides its figures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Service {
    pub name: &'static str,
    /// What all shares cost when it was asked.
    pub market_value: Option<Decimal>,
    pub asked_on: Date,
}

/// What else has to be known about a share in the United States.
#[derive(Debug, Clone, Copy, Default)]
pub struct UsShare<'a> {
    /// The full name on the list of the exchange.
    pub name: &'a str,
    /// The form of the last yearly results: 10-K, or 20-F and 40-F for companies
    /// from other countries.
    pub yearly_form: Option<&'a str>,
    /// Results that are filed and not among the figures.
    pub newer: Option<&'a NewerFiling>,
    /// What a dollar costs in the currency of the figures.
    pub rate: Option<&'a DollarRate>,
}

/// How many years of results and prices count.
pub const YEARS: usize = 5;
/// Growth needs two years; one more shows whether losses are usual.
pub(super) const MIN_YEARS: usize = 3;
/// An older exchange rate is not put next to a price.
const OLDEST_RATE_DAYS: i32 = 10;
/// A year that a later filing states more than so many percent differently is
/// not the same business any more.
const SAME_BUSINESS: i64 = 2;
/// How long before the day one year ago the market may last have been open.
const LONGEST_CLOSURE_DAYS: i32 = 14;

/// A missing figure is a reason in words.
pub(super) type Found<T> = Result<T, String>;

/// The evidence, put in order.
pub(super) struct Facts<'a> {
    pub evidence: &'a Evidence<'a>,
    /// Full years in a row with a stored profit or loss, the latest first.
    pub years: Vec<Period>,
    /// The prices since the last jump, which are all on one scale.
    pub bars: &'a [DailyBar],
    pub jump: Option<Jump>,
}

/// A change of price while the market was closed that trading cannot explain.
/// Exchanges limit the move of one day to 20% for most shares.
#[derive(Debug, Clone, Copy)]
pub(super) struct Jump {
    pub day: Date,
    /// The opening price as a part of the last close.
    pub ratio: Decimal,
}

/// An amount and the figures it was worked out from.
#[derive(Debug, Clone)]
pub(super) struct Amount<'a> {
    pub value: Decimal,
    pub from: Vec<&'a StoredFigure>,
}

impl<'a> From<&'a StoredFigure> for Amount<'a> {
    fn from(stored: &'a StoredFigure) -> Self {
        Self {
            value: stored.figure.value,
            from: vec![stored],
        }
    }
}

impl<'a> Amount<'a> {
    /// Files are not trusted, so a sum or product may not fit.
    pub fn with(
        mut self,
        other: Self,
        work: impl Fn(Decimal, Decimal) -> Option<Decimal>,
    ) -> Found<Self> {
        self.value = fits(work(self.value, other.value))?;
        self.from.extend(other.from);
        Ok(self)
    }
}

/// Whether the filing before gave a clearly different value for the period.
fn is_restated(stored: &StoredFigure) -> bool {
    stored.before.is_some_and(|before| {
        let gap = stored.figure.value.saturating_sub(before).abs();
        gap > before.abs() / Decimal::ONE_HUNDRED * Decimal::from(SAME_BUSINESS)
    })
}

pub(super) fn fits(value: Option<Decimal>) -> Found<Decimal> {
    value.ok_or_else(|| "A figure is zero or too large to calculate with".to_owned())
}

/// The reason for no rating while there are no prices.
pub const NO_PRICES: &str = "No daily prices are stored";

/// The prices after the last jump, which are all on one scale, and the day of
/// that jump.
pub fn since_last_jump(prices: &[DailyBar], market: Market) -> (&[DailyBar], Option<Date>) {
    let (bars, jump) = split_at_jump(prices, market);
    (bars, jump.map(|jump| jump.day))
}

fn split_at_jump(prices: &[DailyBar], market: Market) -> (&[DailyBar], Option<Jump>) {
    let pairs = prices.windows(2).enumerate().rev();
    let mut jumps =
        pairs.filter_map(|(index, pair)| Some((index, Jump::between(&pair[0], &pair[1], market)?)));
    match jumps.next() {
        Some((index, jump)) => (&prices[index + 1..], Some(jump)),
        None => (prices, None),
    }
}

impl<'a> Facts<'a> {
    pub fn gather(evidence: &'a Evidence<'a>) -> Self {
        let mut facts = Self {
            evidence,
            years: Vec::new(),
            bars: evidence.prices,
            jump: None,
        };
        facts.years = facts.years_in_a_row();
        (facts.bars, facts.jump) = split_at_jump(evidence.prices, facts.market());
        facts
    }

    pub fn market(&self) -> Market {
        match self.evidence.us {
            Some(_) => Market::UnitedStates,
            None => Market::India,
        }
    }

    fn years_in_a_row(&self) -> Vec<Period> {
        // Some quarterly reports in the United States also state the last twelve
        // months, which are no financial year.
        let us = self.market() == Market::UnitedStates;
        let figures = self.evidence.figures.iter();
        let years = figures.filter(|f| !us || f.audited != Some(false));
        let years = years.map(|f| f.figure.period);
        let years = years.filter(|p| p.length() == Some(PeriodLength::Year));
        let years: BTreeSet<Period> = years.collect();
        let years = years.into_iter();
        let mut known: Vec<Period> = years.filter(|year| self.profit(*year).is_ok()).collect();
        known.sort_by_key(|year| std::cmp::Reverse(year.end()));
        let mut row: Vec<Period> = Vec::new();
        for year in known {
            let follows = |later: &Period| later.start() == year.end().tomorrow().ok();
            if row.last().is_none_or(follows) {
                row.push(year);
            }
        }
        row.truncate(YEARS);
        row
    }

    /// The latest year and the one before it.
    pub fn last_two_years(&self) -> Found<(Period, Period)> {
        if let [latest, previous, _, ..] = self.years[..] {
            return Ok((latest, previous));
        }
        let stored = match &self.years[..] {
            [] => "none is stored".to_owned(),
            years => {
                let ends: Vec<_> = years.iter().map(|y| y.end().to_string()).collect();
                format!("stored are only those to {}", ends.join(" and "))
            }
        };
        let mut reason =
            format!("The results of {MIN_YEARS} full years in a row are needed; {stored}");
        // A year can be there and lack the one figure that counts.
        let years = self.evidence.figures.iter().map(|f| f.figure.period);
        let years = years.filter(|p| p.length() == Some(PeriodLength::Year));
        if let Some(year) = years.filter(|year| self.profit(*year).is_err()).max() {
            let missing = Metric::NetProfitOwners.label();
            reason += &format!(". {}: {missing} is not stored", year.title());
        }
        Err(reason)
    }

    pub fn latest_year(&self) -> Found<Period> {
        self.last_two_years().map(|(latest, _)| latest)
    }

    pub fn figure(&self, metric: Metric, period: Period) -> Found<&'a StoredFigure> {
        let mut figures = self.evidence.figures.iter();
        let found = figures.find(|f| f.figure.metric == metric && f.figure.period == period);
        found.ok_or_else(|| format!("{}: {} is not stored", period.title(), metric.label()))
    }

    /// What the company sells, or for a bank in India the interest it earns.
    /// Banks in the United States state their income after interest paid, which
    /// follows the interest rates less.
    pub fn sales(&self, period: Period) -> Found<&'a StoredFigure> {
        let metrics = self.sales_metrics().iter();
        let mut found = metrics.map(|metric| self.figure(*metric, period));
        let first = found.next().unwrap_or_else(|| Err(String::new()));
        first.or_else(|missing| found.find_map(Result::ok).ok_or(missing))
    }

    pub fn sales_metrics(&self) -> &'static [Metric] {
        match (self.evidence.kind, self.market()) {
            (EntityKind::Bank, Market::India) => &[Metric::InterestEarned],
            (EntityKind::Bank, Market::UnitedStates) => &[Metric::Revenue, Metric::InterestEarned],
            _ => &[Metric::Revenue],
        }
    }

    /// A figure of the latest years, the latest first, as far back as it stands
    /// for the same business. There are at least two.
    pub fn comparable(
        &self,
        find: impl Fn(Period) -> Found<&'a StoredFigure>,
    ) -> Found<Vec<&'a StoredFigure>> {
        let (latest, previous) = self.last_two_years()?;
        let mut row = vec![find(latest)?, find(previous)?];
        for year in &self.years[2..] {
            let later = row[row.len() - 1];
            let Ok(figure) = find(*year) else { break };
            // Within one filing all years are counted in the same way.
            if figure.file_name != later.file_name && is_restated(later) {
                break;
            }
            row.push(figure);
        }
        Ok(row)
    }

    /// The rate for amounts in another currency than the prices, or nothing if
    /// none is needed.
    pub fn rate(&self) -> Found<Option<&'a DollarRate>> {
        let books = self.books();
        let prices = self.market().currency();
        if books == prices {
            return Ok(None);
        }
        let rate = self.evidence.us.and_then(|us| us.rate);
        let rate = rate.filter(|rate| rate.currency == books && prices == Currency::USD);
        let rate =
            rate.ok_or_else(|| format!("There is no exchange rate from {prices} to {books}"))?;
        let last = self.last_bar()?.day;
        if (rate.day - last).get_days().abs() > OLDEST_RATE_DAYS {
            return Err(format!(
                "The exchange rate from {prices} to {books} is from {}, and the last price from {last}",
                rate.day
            ));
        }
        Ok(Some(rate))
    }

    /// The profit that belongs to the company's own shareholders. A data
    /// service gives the one of the whole group, for every year in the same
    /// way, so that is what its years are compared by.
    pub fn profit(&self, period: Period) -> Found<&'a StoredFigure> {
        if self.is_collected() {
            return self.figure(Metric::NetProfit, period);
        }
        self.owners(Metric::NetProfitOwners, Metric::NetProfit, period)
    }

    /// The profit that is set against the equity of the same shareholders.
    pub fn profit_on_equity(&self, year: Period) -> Found<&'a StoredFigure> {
        let found = self.figure(Metric::NetProfitOwners, year);
        match self.evidence.service {
            None => self.profit(year),
            Some(service) => found.map_err(|_| {
                format!(
                    "{}: {} does not give the part of the owners, and it cannot be worked out",
                    year.title(),
                    service.name
                )
            }),
        }
    }

    /// Whether the figures are from a data service and not from filings.
    pub fn is_collected(&self) -> bool {
        self.evidence.service.is_some()
    }

    /// Whether a rating is given without a measure that cannot be worked out.
    pub fn may_lack(&self, measure: Measure) -> bool {
        let of_owners = self.is_collected() && measure == Measure::ReturnOnEquity;
        measure.may_be_missing() || of_owners
    }

    /// The equity that belongs to the company's own shareholders.
    pub fn equity(&self, day: Date) -> Found<Amount<'a>> {
        let day = Period::Instant(day);
        if self.evidence.kind == EntityKind::Bank && self.market() == Market::India {
            let capital = Amount::from(self.figure(Metric::PaidUpEquity, day)?);
            let reserves = self.figure(Metric::ReservesAndSurplus, day)?;
            return capital.with(reserves.into(), Decimal::checked_add);
        }
        self.owners(Metric::EquityOwners, Metric::TotalEquity, day)
            .map(Amount::from)
    }

    /// Takes the owners' figure, or the total where nobody else has a share in
    /// it: in the results of one company alone, in the older layout, whose
    /// totals leave minority holders out, and in filings with the SEC when the
    /// earnings per share show it.
    fn owners(&self, owners: Metric, total: Metric, period: Period) -> Found<&'a StoredFigure> {
        self.figure(owners, period).or_else(|missing| {
            let stored = self.figure(total, period).map_err(|_| missing.clone())?;
            let older_layout = self.evidence.kind == EntityKind::General
                && stored.standard == AccountingStandard::IndianGaap;
            let all_theirs = self.evidence.basis == Basis::Standalone
                || older_layout
                || self.no_minority(period);
            all_theirs.then_some(stored).ok_or(missing)
        })
    }

    pub fn lost_money(&self) -> bool {
        let Some(year) = self.years.first() else {
            return false;
        };
        let is_loss = |stored: &StoredFigure| stored.figure.value < Decimal::ZERO;
        // Minority holders can have a profit while the owners have a loss.
        let per_share = self.figure(Metric::BasicEps, *year);
        self.profit(*year).is_ok_and(is_loss)
            || (self.is_collected() && per_share.is_ok_and(is_loss))
    }

    pub fn last_bar(&self) -> Found<&'a DailyBar> {
        let last = self.bars.last();
        last.ok_or_else(|| NO_PRICES.to_owned())
    }

    /// The last day and the trading day one year before it.
    pub fn year_of_prices(&self) -> Found<(&'a DailyBar, &'a DailyBar)> {
        let last = self.last_bar()?;
        let wanted = last.day.saturating_sub(1.year());
        let later = self.bars.partition_point(|bar| bar.day <= wanted);
        let before = later.checked_sub(1).map(|index| &self.bars[index]);
        let near = |bar: &&DailyBar| bar.day.saturating_add(LONGEST_CLOSURE_DAYS.days()) >= wanted;
        match before {
            None => Err(format!(
                "One year of prices on the same scale is needed; they start on {}",
                self.bars[0].day
            )),
            Some(bar) => Some(bar)
                .filter(near)
                .map(|bar| (last, bar))
                .ok_or_else(|| {
                    format!("There are no prices near {wanted}, one year before the last")
                }),
        }
    }
}

impl Jump {
    /// Real openings between 2016 and 2026 stayed within 20% down and 22% up
    /// for 22 shares, the wildest included, and demergers moved prices by 28.9%
    /// or more. A bonus of one share for three takes off 25%.
    ///
    /// Exchanges in the United States have no daily limits, so there only a
    /// move as large as a split of two for one stands out.
    fn between(before: &DailyBar, now: &DailyBar, market: Market) -> Option<Self> {
        let ratio = now.open.checked_div(before.close)?;
        let usual = match market {
            Market::India => Decimal::new(76, 2)..=Decimal::new(130, 2),
            Market::UnitedStates => Decimal::new(55, 2)..=Decimal::new(180, 2),
        };
        (!usual.contains(&ratio)).then_some(Self {
            day: now.day,
            ratio,
        })
    }
}
