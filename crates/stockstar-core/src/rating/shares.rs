//! The number of shares, on which P/E and P/B stand and fall.
//!
//! Results in India state the paid-up value of all shares and the face value of
//! one. Filings with the SEC count the shares themselves, twice: on the cover
//! page, and as the average behind the earnings per share. Some of them are
//! filed in thousands by mistake, so a count is used only when the filed profit
//! per share confirms it.

use jiff::{ToSpan, civil::Date};
use rust_decimal::Decimal;

use super::facts::{Amount, Facts, Found, fits};
use crate::{Currency, Market, Metric, Period, Represents, StoredFigure, group_thousands};

/// A cover page counts the shares a few weeks after the end of the year.
const LONGEST_COVER_DAYS: i32 = 150;
/// How far the profit per share may be from the filed one, in percent. Shares
/// with a right to extra dividends explain small gaps.
const FITS_WITHIN: i64 = 5;
/// How exactly it has to fit to show that no part belongs to minority holders.
const FITS_EXACTLY: i64 = 1;

/// All shares of the company, and the day of that count.
#[derive(Debug, Clone)]
pub(super) struct Counted<'a> {
    pub shares: Amount<'a>,
    pub day: Date,
    /// The figure that the count comes from.
    pub from: &'a StoredFigure,
}

/// What the filed earnings per share of a year confirm.
struct Confirmed<'a> {
    profit: &'a StoredFigure,
    /// Whether it is the average that fits, or only the count on the cover.
    average: bool,
}

impl<'a> Facts<'a> {
    /// The latest number of shares.
    pub fn counted(&self) -> Found<Counted<'a>> {
        match self.market() {
            Market::India if self.is_collected() => {
                let from = self.latest(Metric::SharesOutstanding)?;
                Ok(Counted {
                    shares: from.into(),
                    day: from.figure.period.end(),
                    from,
                })
            }
            Market::India => {
                let day = self.latest(Metric::PaidUpEquity)?.figure.period.end();
                Ok(Counted {
                    shares: self.paid_up_shares(day)?,
                    day,
                    from: self.figure(Metric::PaidUpEquity, Period::Instant(day))?,
                })
            }
            Market::UnitedStates => {
                let from = self.filed_count()?;
                if from.figure.value <= Decimal::ZERO {
                    return Err("The filed number of shares is zero".to_owned());
                }
                Ok(Counted {
                    shares: from.into(),
                    day: from.figure.period.end(),
                    from,
                })
            }
        }
    }

    /// The number of shares on a day: their paid-up value divided by the face
    /// value of one.
    pub fn paid_up_shares(&self, day: Date) -> Found<Amount<'a>> {
        let day = Period::Instant(day);
        let paid_up = self.figure(Metric::PaidUpEquity, day)?;
        let face_value = self.figure(Metric::FaceValue, day)?;
        let shares = Amount::from(paid_up).with(face_value.into(), Decimal::checked_div)?;
        if shares.value <= Decimal::ZERO {
            return Err(format!("{}: there are no paid-up shares", day.title()));
        }
        Ok(shares)
    }

    fn latest(&self, metric: Metric) -> Found<&'a StoredFigure> {
        let figures = self.evidence.figures.iter();
        let of_metric = figures.filter(|f| f.figure.metric == metric);
        // Of the periods that end on one day, the shortest is the latest news.
        let latest = of_metric.max_by_key(|f| (f.figure.period.end(), f.figure.period.start()));
        latest.ok_or_else(|| "The number of shares is not stored".to_owned())
    }

    fn filed_count(&self) -> Found<&'a StoredFigure> {
        let confirmed = self.confirmed()?;
        let cover = self.latest(Metric::SharesOutstanding);
        if !confirmed.average {
            return cover;
        }
        let average = self.latest(Metric::AverageShares)?;
        let Ok(cover) = cover else {
            // Companies with several kinds of shares count each one apart.
            return Ok(average);
        };
        if cover.figure.period.end() < average.figure.period.end() {
            return Ok(average);
        }
        // Far fewer are often those of one kind of share alone.
        let ratio = cover.figure.value.checked_div(average.figure.value);
        let near = Decimal::new(8, 1)..=Decimal::TWO;
        if ratio.is_some_and(|ratio| near.contains(&ratio)) {
            return Ok(cover);
        }
        Err(format!(
            "the cover page counts {} shares on {}, but the average of the period before it is {}",
            group_thousands(cover.figure.value, 0),
            cover.figure.period.end(),
            group_thousands(average.figure.value, 0)
        ))
    }

    /// Finds the profit and the number of shares of the latest year that give
    /// the filed earnings per share.
    fn confirmed(&self) -> Found<Confirmed<'a>> {
        let year = self.latest_year()?;
        let per_share = self
            .figure(Metric::DilutedEps, year)
            .or_else(|_| self.figure(Metric::BasicEps, year))?;
        let ordinary = self.figure(Metric::NetProfitOrdinary, year);
        let profits = [ordinary, self.profit(year)];
        let average = self.figure(Metric::AverageShares, year);
        let counts = [(average, true), (self.cover_after(year.end()), false)];
        for (count, average) in counts {
            let Ok(count) = count else { continue };
            let profits = profits.iter().flatten().copied();
            for profit in profits {
                if gives(profit, count, per_share)? {
                    return Ok(Confirmed { profit, average });
                }
            }
        }
        Err(format!(
            "{}: profit divided by the number of shares is not the filed earnings per share",
            year.title()
        ))
    }

    /// Whether the filed earnings per share show that the whole profit of a
    /// year, or the year that ends on a day, belongs to the company's own
    /// shareholders.
    pub fn no_minority(&self, period: Period) -> bool {
        if self.market() != Market::UnitedStates {
            return false;
        }
        let year = match period {
            Period::Duration { .. } => Some(period),
            Period::Instant(day) => self.years.iter().copied().find(|year| year.end() == day),
        };
        let shows = || -> Found<bool> {
            let year = year.ok_or("")?;
            let whole = self.figure(Metric::NetProfit, year)?;
            if let Ok(owners) = self.figure(Metric::NetProfitOwners, year) {
                return Ok(owners.figure.value == whole.figure.value);
            }
            let count = self.figure(Metric::AverageShares, year)?;
            let per_share = self.figure(Metric::DilutedEps, year)?;
            let (profit, gap) = gap(whole, count, per_share)?;
            let allowed = profit / Decimal::ONE_HUNDRED * Decimal::from(FITS_EXACTLY);
            Ok(gap <= allowed)
        };
        shows().unwrap_or(false)
    }

    /// The count on the cover page of the filing with the results to `end`.
    fn cover_after(&self, end: Date) -> Found<&'a StoredFigure> {
        let last = end.saturating_add(LONGEST_COVER_DAYS.days());
        let figures = self.evidence.figures.iter();
        let covers = figures.filter(|f| {
            let day = f.figure.period.end();
            f.figure.metric == Metric::SharesOutstanding && (end..=last).contains(&day)
        });
        let first = covers.min_by_key(|f| f.figure.period.end());
        first.ok_or_else(|| "The number of shares is not stored".to_owned())
    }

    /// The profit of the latest year that the ordinary shares have a claim to.
    pub fn profit_for_shares(&self) -> Found<&'a StoredFigure> {
        match self.market() {
            Market::India => self.profit(self.latest_year()?),
            Market::UnitedStates => Ok(self.confirmed()?.profit),
        }
    }

    /// How many shares of the company one listed share stands for.
    pub fn in_one_listed(&self) -> Found<Decimal> {
        let Some(us) = &self.evidence.us else {
            return Ok(Decimal::ONE);
        };
        let at_home = !matches!(us.yearly_form, Some("20-F"));
        match Represents::from_name(us.name) {
            Represents::Shares(shares) => Ok(shares),
            // Companies that report like American ones, and those from Canada,
            // list their own shares.
            Represents::Unknown if at_home => Ok(Decimal::ONE),
            Represents::Unknown | Represents::Unstated => Err(
                "the list of the exchange does not say how many shares of the company one listed \
                 share stands for"
                    .to_owned(),
            ),
        }
    }

    /// What all shares together cost at a price, in the currency of the prices.
    pub fn value_at(&self, close: Decimal) -> Found<Amount<'a>> {
        let mut value = self.counted()?.shares;
        let listed = fits(value.value.checked_div(self.in_one_listed()?))?;
        value.value = fits(listed.checked_mul(close))?;
        Ok(value)
    }

    /// The same at the last close, in the currency of the figures. The number of
    /// shares is used in place of the filed earnings per share, because past
    /// earnings per share do not change when shares are split, and past prices
    /// do.
    pub fn market_value(&self) -> Found<(Amount<'a>, &'a crate::DailyBar)> {
        let last = self.last_bar()?;
        let mut value = self.value_at(last.close)?;
        if let Some(rate) = self.rate()? {
            value.value = fits(value.value.checked_mul(rate.per_dollar))?;
        }
        Ok((value, last))
    }

    /// The currency of the amounts, of which there has to be one. Results in
    /// India are always in rupees.
    pub fn books(&self) -> Currency {
        if self.market() == Market::India {
            return Currency::INR;
        }
        let profit = self.latest_year().and_then(|year| self.profit(year));
        profit.map_or(self.market().currency(), |profit| profit.figure.currency)
    }
}

/// Whether the profit divided by the number of shares gives the filed amount.
fn gives(profit: &StoredFigure, count: &StoredFigure, per_share: &StoredFigure) -> Found<bool> {
    let (profit, gap) = gap(profit, count, per_share)?;
    let count = count.figure.value;
    // The amount per share is rounded to a cent.
    let rounding = count.abs() / Decimal::from(200);
    let allowed = profit / Decimal::ONE_HUNDRED * Decimal::from(FITS_WITHIN);
    Ok(count > Decimal::ZERO && gap <= fits(allowed.checked_add(rounding))?)
}

/// The size of the profit, and how far the filed amount per share times the
/// number of shares is from it.
fn gap(
    profit: &StoredFigure,
    count: &StoredFigure,
    per_share: &StoredFigure,
) -> Found<(Decimal, Decimal)> {
    let profit = profit.figure.value;
    let implied = fits(per_share.figure.value.checked_mul(count.figure.value))?;
    let gap = fits(implied.checked_sub(profit))?;
    Ok((profit.abs(), gap.abs()))
}
