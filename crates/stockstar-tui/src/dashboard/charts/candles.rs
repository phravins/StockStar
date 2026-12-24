//! One candle for each day, week or month, made of the exact stored prices.

use std::ops::Range;

use jiff::civil::Date;
use rust_decimal::Decimal;
use stockstar_core::DailyBar;

/// How much time one candle stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Step {
    #[default]
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Step {
    const ALL: [Self; 5] = [
        Self::Day,
        Self::Week,
        Self::Month,
        Self::Quarter,
        Self::Year,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Quarter => "quarter",
            Self::Year => "year",
        }
    }

    /// The same for all days of one candle.
    fn group(self, day: Date) -> (i16, i16) {
        let month = i16::from(day.month());
        match self {
            Self::Day => (day.year(), day.day_of_year()),
            Self::Week => {
                let week = day.iso_week_date();
                (week.year(), i16::from(week.week()))
            }
            Self::Month => (day.year(), month),
            Self::Quarter => (day.year(), (month - 1) / 3),
            Self::Year => (day.year(), 0),
        }
    }

    fn joins(self, one: &DailyBar, other: &DailyBar) -> bool {
        self.group(one.day) == self.group(other.day)
    }

    /// How many candles these days are.
    pub fn count(self, bars: &[DailyBar]) -> usize {
        bars.chunk_by(|a, b| self.joins(a, b)).count()
    }

    /// This step, or the next longer one with which these days are no more
    /// candles than that.
    pub fn that_fits(self, bars: &[DailyBar], most: usize) -> Self {
        let mut steps = Self::ALL.into_iter().filter(|step| *step >= self);
        steps
            .find(|step| step.count(bars) <= most)
            .unwrap_or(Self::Year)
    }

    /// The first day of the last `most` candles.
    pub fn start_of_last(self, bars: &[DailyBar], most: usize) -> usize {
        let groups = bars.chunk_by(|a, b| self.joins(a, b));
        let lengths: Vec<usize> = groups.map(<[DailyBar]>::len).collect();
        let days: usize = lengths.iter().rev().take(most).sum();
        bars.len() - days
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candle {
    pub first: Date,
    pub last: Date,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    pub volume: u64,
    /// Its days among all days of the share.
    pub days: Range<usize>,
    /// The price of today so far is not.
    pub is_final: bool,
}

impl Candle {
    fn of(bars: &[DailyBar], days: Range<usize>) -> Option<Self> {
        let bars = &bars[days.clone()];
        let (first, last) = (bars.first()?, bars.last()?);
        Some(Self {
            first: first.day,
            last: last.day,
            open: first.open,
            high: bars.iter().map(|bar| bar.high).max()?,
            low: bars.iter().map(|bar| bar.low).min()?,
            close: last.close,
            volume: bars.iter().map(|bar| bar.volume).sum(),
            days,
            is_final: true,
        })
    }

    /// The price of today so far. `place` is the one after the last stored day.
    pub fn of_today(bar: &DailyBar, place: usize) -> Option<Self> {
        let candle = Self::of(std::slice::from_ref(bar), 0..1)?;
        Some(Self {
            days: place..place,
            is_final: false,
            ..candle
        })
    }

    pub fn holds(&self, day: Date) -> bool {
        self.first <= day && day <= self.last
    }
}

/// The candles of the days in a window. A candle at its edge has all of its
/// days, also those outside.
pub fn gather(bars: &[DailyBar], window: Range<usize>, step: Step) -> Vec<Candle> {
    let Range { mut start, mut end } = window;
    while start > 0 && start < bars.len() && step.joins(&bars[start - 1], &bars[start]) {
        start -= 1;
    }
    while end > 0 && end < bars.len() && step.joins(&bars[end - 1], &bars[end]) {
        end += 1;
    }
    let mut candles = Vec::new();
    for days in bars[start..end].chunk_by(|a, b| step.joins(a, b)) {
        let next = start + days.len();
        candles.extend(Candle::of(bars, start..next));
        start = next;
    }
    candles
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;

    use super::*;

    /// A price for each weekday, all of them different.
    fn trade(first: &str, count: usize) -> Vec<DailyBar> {
        let first: Date = first.parse().unwrap();
        let days = first.series(1.day());
        let open = days.filter(|day| day.weekday().to_monday_zero_offset() < 5);
        let bars = open.take(count).zip(0i64..).map(|(day, index)| {
            let middle = 100 + (index * 37) % 23;
            DailyBar {
                day,
                open: Decimal::from(middle),
                high: Decimal::from(middle + 2 + index % 5),
                low: Decimal::from(middle - 3 - index % 4),
                close: Decimal::from(middle + 1),
                volume: 1000 + index as u64,
            }
        });
        bars.collect()
    }

    #[test]
    fn weeks_and_months_add_up_to_the_days() {
        // Over New Year, whose week belongs to both years.
        let bars = trade("2024-11-04", 300);
        for step in Step::ALL {
            let candles = gather(&bars, 0..bars.len(), step);
            assert_eq!(candles.len(), step.count(&bars));
            let volume: u64 = candles.iter().map(|candle| candle.volume).sum();
            assert_eq!(volume, bars.iter().map(|bar| bar.volume).sum::<u64>());
            let mut next = 0;
            for candle in &candles {
                assert_eq!(candle.days.start, next);
                next = candle.days.end;
                let days = &bars[candle.days.clone()];
                assert_eq!(candle.open, days[0].open);
                assert_eq!(candle.close, days[days.len() - 1].close);
                assert!(days.iter().all(|bar| bar.high <= candle.high));
                assert!(days.iter().any(|bar| bar.high == candle.high));
                assert!(days.iter().all(|bar| bar.low >= candle.low));
                assert!(days.iter().any(|bar| bar.low == candle.low));
            }
            assert_eq!(next, bars.len());
        }
        let weeks = gather(&bars, 0..bars.len(), Step::Week);
        assert!(weeks.iter().all(|week| week.days.len() == 5));
        assert_eq!(weeks[8].first.to_string(), "2024-12-30");
        assert_eq!(weeks[8].last.to_string(), "2025-01-03");
    }

    #[test]
    fn a_candle_at_the_edge_is_whole() {
        let bars = trade("2025-01-06", 20);
        // From Wednesday of the first week to Tuesday of the third.
        let weeks = gather(&bars, 2..12, Step::Week);
        let days: Vec<Range<usize>> = weeks.into_iter().map(|week| week.days).collect();
        assert_eq!(days, [0..5, 5..10, 10..15]);
        assert_eq!(gather(&bars, 3..3, Step::Day), []);
        assert_eq!(gather(&[], 0..0, Step::Week), []);
    }

    #[test]
    fn longer_steps_are_taken_until_all_days_fit() {
        let bars = trade("2020-01-06", 1000);
        let fits = |most| Step::Day.that_fits(&bars, most);
        assert_eq!(fits(1000), Step::Day);
        assert_eq!(fits(999), Step::Week);
        assert_eq!(fits(199), Step::Month);
        assert_eq!(fits(40), Step::Quarter);
        assert_eq!(fits(5), Step::Year);
        assert_eq!(fits(1), Step::Year);
        // What the user chose is never made shorter.
        assert_eq!(Step::Month.that_fits(&bars, 1000), Step::Month);
        assert_eq!(Step::Day.start_of_last(&bars, 30), 970);
        assert_eq!(Step::Week.start_of_last(&bars, 3), 985);
        assert_eq!(Step::Week.start_of_last(&bars, 9999), 0);
    }
}
