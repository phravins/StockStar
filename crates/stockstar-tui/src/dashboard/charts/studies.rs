//! What is worked out from the daily closes: averages, the relative strength
//! and the fall from the highest price. And the days that mean something.

use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::{Decimal, prelude::ToPrimitive};
use stockstar_core::DailyBar;

use super::Company;

/// How many closes the averages cover.
pub const AVERAGES: [usize; 3] = [20, 50, 200];
/// The relative strength compares the gains and the losses of so many days.
pub const STRENGTH_DAYS: usize = 14;

/// One day.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub close: f64,
    /// The averages over [`AVERAGES`], once there are as many days.
    pub averages: [Option<Decimal>; 3],
    /// From 0 to 100. There is none while the price does not move.
    pub strength: Option<f64>,
    /// The change from the highest close so far, in percent.
    pub fall: f64,
}

pub fn points(bars: &[DailyBar]) -> Vec<Point> {
    let mut sums = [Decimal::ZERO; 3];
    let mut peak = f64::MIN;
    let strengths = strengths(bars);
    let mut points = Vec::with_capacity(bars.len());
    for (index, bar) in bars.iter().enumerate() {
        let mut averages = [None; 3];
        for ((days, sum), average) in AVERAGES.into_iter().zip(&mut sums).zip(&mut averages) {
            *sum += bar.close;
            if let Some(gone) = index.checked_sub(days) {
                *sum -= bars[gone].close;
            }
            if index + 1 >= days {
                *average = sum.checked_div(Decimal::from(days));
            }
        }
        let close = bar.close.to_f64().unwrap_or(0.0);
        peak = close.max(peak);
        points.push(Point {
            close,
            averages,
            strength: strengths[index],
            fall: if peak > 0.0 {
                (close / peak - 1.0) * 100.0
            } else {
                0.0
            },
        });
    }
    points
}

/// The relative strength index of Wilder, who made the first average of the
/// first days and from then on counts each new day as one of 14.
fn strengths(bars: &[DailyBar]) -> Vec<Option<f64>> {
    let mut found = vec![None; bars.len()];
    let (mut gains, mut losses) = (0.0, 0.0);
    let days = STRENGTH_DAYS as f64;
    for (index, pair) in bars.windows(2).enumerate() {
        let change = (pair[1].close - pair[0].close).to_f64().unwrap_or(0.0);
        let (gain, loss) = (change.max(0.0), (-change).max(0.0));
        if index < STRENGTH_DAYS {
            gains += gain / days;
            losses += loss / days;
        } else {
            gains = (gains * (days - 1.0) + gain) / days;
            losses = (losses * (days - 1.0) + loss) / days;
        }
        let both = gains + losses;
        if index + 1 >= STRENGTH_DAYS && both > 0.0 {
            found[index + 1] = Some(100.0 * gains / both);
        }
    }
    found
}

/// A day that stands out: "R" for results and "S" for a split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub day: Date,
    pub letter: &'static str,
    pub text: String,
}

pub fn marks(company: &Company) -> Vec<Mark> {
    let mut marks = BTreeMap::new();
    for filing in &company.filings {
        let end = filing.period.end().strftime("%d %b %Y");
        marks.insert(
            filing.filed.date,
            Mark {
                day: filing.filed.date,
                letter: "R",
                text: format!("results to {end} filed"),
            },
        );
    }
    let split = company.history.as_ref().and_then(|h| h.rescaled_on);
    if let Some(day) = split {
        let text = "a new scale since then, as after a split or bonus".to_owned();
        let letter = "S";
        marks.insert(day, Mark { day, letter, text });
    }
    marks.into_values().collect()
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;

    use super::*;

    fn bars(closes: impl IntoIterator<Item = i64>) -> Vec<DailyBar> {
        let first = Date::constant(2025, 1, 1);
        let bars = (0..).zip(closes).map(|(index, close): (i32, i64)| {
            let close = Decimal::from(close);
            DailyBar {
                day: first.saturating_add(index.days()),
                open: close,
                high: close,
                low: close,
                close,
                volume: 1,
            }
        });
        bars.collect()
    }

    #[test]
    fn the_averages_start_after_enough_days() {
        let points = points(&bars((1..=200).chain([100])));
        let exactly = |tenths: i64| Some(Decimal::new(tenths, 3));
        assert_eq!(points[18].averages, [None; 3]);
        assert_eq!(points[19].averages, [exactly(10_500), None, None]);
        assert_eq!(points[49].averages[1], exactly(25_500));
        assert_eq!(points[198].averages[2], None);
        // From 1 to 200, and then from 2 to 200 with a 100 at the end.
        assert_eq!(points[199].averages[2], exactly(100_500));
        assert_eq!(points[200].averages[2], exactly(100_995));
        assert_eq!((points[199].fall, points[200].fall), (0.0, -50.0));
    }

    #[test]
    fn the_strength_weighs_gains_against_losses() {
        let of = |closes: Vec<i64>| points(&bars(closes));
        let up = of((1..=20).collect());
        assert_eq!(up[13].strength, None);
        assert_eq!(up[14].strength, Some(100.0));
        let down = of((1..=20).rev().collect());
        assert_eq!(down[19].strength, Some(0.0));
        let up_and_down = of((0..15).map(|day| 100 + day % 2).collect());
        assert_eq!(up_and_down[14].strength, Some(50.0));
        // Seven gains and seven losses of 1, and then a gain of 6: 6.5 to 0.5
        // times 13, and the 6 on top.
        let more = of((0..15).map(|day| 100 + day % 2).chain([106]).collect());
        let strength = more[15].strength.unwrap();
        assert!((strength - 100.0 * 12.5 / 19.0).abs() < 1e-9, "{strength}");
        // A price that never moves has none.
        assert_eq!(of(vec![100; 30])[29].strength, None);
    }
}
