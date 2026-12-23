use jiff::{ToSpan, civil::Date};
use rust_decimal::Decimal;

use crate::{
    AccountingStandard, Basis, DailyBar, EntityKind, Market, Metric, Period, PeriodLength,
    StoredFigure,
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
}

/// How many years of results and prices count.
pub const YEARS: usize = 5;
/// Growth needs two years; one more shows whether losses are usual.
const MIN_YEARS: usize = 3;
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

pub(super) fn fits(value: Option<Decimal>) -> Found<Decimal> {
    value.ok_or_else(|| "A figure is zero or too large to calculate with".to_owned())
}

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
        (facts.bars, facts.jump) = split_at_jump(evidence.prices, Market::India);
        facts
    }

    fn years_in_a_row(&self) -> Vec<Period> {
        let years = self.evidence.figures.iter().map(|f| f.figure.period);
        let years = years.filter(|p| p.length() == Some(PeriodLength::Year));
        let mut known: Vec<Period> = years.filter(|year| self.profit(*year).is_ok()).collect();
        known.sort_by_key(|year| std::cmp::Reverse(year.end()));
        known.dedup();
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

    /// What the company sells, or for a bank the interest it earns.
    pub fn sales(&self, period: Period) -> Found<&'a StoredFigure> {
        let metric = match self.evidence.kind {
            EntityKind::Bank => Metric::InterestEarned,
            EntityKind::General | EntityKind::Nbfc => Metric::Revenue,
        };
        self.figure(metric, period)
    }

    /// The profit that belongs to the company's own shareholders.
    pub fn profit(&self, period: Period) -> Found<&'a StoredFigure> {
        self.owners(Metric::NetProfitOwners, Metric::NetProfit, period)
    }

    /// The equity that belongs to the company's own shareholders.
    pub fn equity(&self, day: Date) -> Found<Amount<'a>> {
        let day = Period::Instant(day);
        if self.evidence.kind == EntityKind::Bank {
            let capital = Amount::from(self.figure(Metric::PaidUpEquity, day)?);
            let reserves = self.figure(Metric::ReservesAndSurplus, day)?;
            return capital.with(reserves.into(), Decimal::checked_add);
        }
        self.owners(Metric::EquityOwners, Metric::TotalEquity, day)
            .map(Amount::from)
    }

    /// Takes the owners' figure, or the total where nobody else has a share in
    /// it: in the results of one company alone, and in the older layout, whose
    /// totals leave minority holders out.
    fn owners(&self, owners: Metric, total: Metric, period: Period) -> Found<&'a StoredFigure> {
        self.figure(owners, period).or_else(|missing| {
            let stored = self.figure(total, period).map_err(|_| missing.clone())?;
            let older_layout = self.evidence.kind == EntityKind::General
                && stored.standard == AccountingStandard::IndianGaap;
            let all_theirs = self.evidence.basis == Basis::Standalone || older_layout;
            all_theirs.then_some(stored).ok_or(missing)
        })
    }

    pub fn lost_money(&self) -> bool {
        let latest = self.years.first();
        latest.is_some_and(|year| {
            self.profit(*year)
                .is_ok_and(|p| p.figure.value < Decimal::ZERO)
        })
    }

    /// The number of shares on a day: their paid-up value divided by the face
    /// value of one.
    pub fn shares_on(&self, day: Date) -> Found<Amount<'a>> {
        let day = Period::Instant(day);
        let paid_up = self.figure(Metric::PaidUpEquity, day)?;
        let face_value = self.figure(Metric::FaceValue, day)?;
        let shares = Amount::from(paid_up).with(face_value.into(), Decimal::checked_div)?;
        if shares.value <= Decimal::ZERO {
            return Err(format!("{}: there are no paid-up shares", day.title()));
        }
        Ok(shares)
    }

    /// The day of the latest filing that gives the number of shares.
    pub fn share_count_day(&self) -> Found<Date> {
        let figures = self.evidence.figures.iter().map(|f| &f.figure);
        let days = figures.filter(|f| f.metric == Metric::PaidUpEquity);
        let latest = days.map(|f| f.period.end()).max();
        latest.ok_or_else(|| "The number of shares is not stored".to_owned())
    }

    /// What all shares together cost at the last close. The number of shares is
    /// used in place of the filed earnings per share, because past earnings per
    /// share do not change when shares are split, and past prices do.
    pub fn market_value(&self) -> Found<(Amount<'a>, &'a DailyBar)> {
        let last = self.last_bar()?;
        let mut value = self.shares_on(self.share_count_day()?)?;
        value.value = fits(value.value.checked_mul(last.close))?;
        Ok((value, last))
    }

    pub fn last_bar(&self) -> Found<&'a DailyBar> {
        let last = self.bars.last();
        last.ok_or_else(|| "No daily prices are stored".to_owned())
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
