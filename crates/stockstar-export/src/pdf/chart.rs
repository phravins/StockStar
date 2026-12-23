//! Draws the closing prices of the last years with their long average.

use jiff::{ToSpan, civil::Date};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use stockstar_core::{DailyBar, Market};

use super::{
    fonts::Weight,
    page::{BLUE, GREY, INK, LEFT, LINE, Mark, ORANGE, Pages, RIGHT},
};
use crate::sign;

const YEARS: i32 = 5;
const HEIGHT: f32 = 158.0;
const AVERAGE_DAYS: usize = 200;
const SIZE: f32 = 7.5;
/// Longer without a price, the share was not traded and the line has a gap.
const LONGEST_GAP: i32 = 21;

/// `bars` are on one scale, oldest first.
pub fn draw(pages: &mut Pages, bars: &[DailyBar], market: Market) {
    let Some(last) = bars.last() else {
        return;
    };
    let start = last.day.saturating_sub(YEARS.years());
    let shown = bars.partition_point(|bar| bar.day < start);
    if bars.len() - shown < 2 {
        return;
    }
    let first_day = bars[shown].day;
    let closes: Vec<(Date, f64)> = bars
        .iter()
        .map(|bar| (bar.day, bar.close.to_f64().unwrap_or_default()))
        .collect();
    let averages: Vec<(Date, f64)> = closes
        .windows(AVERAGE_DAYS)
        .filter_map(|window| {
            let sum: f64 = window.iter().map(|(_, close)| close).sum();
            let (day, _) = window.last()?;
            Some((*day, sum / AVERAGE_DAYS as f64))
        })
        .filter(|(day, _)| *day >= first_day)
        .collect();
    let closes = &closes[shown..];

    pages.heading(
        &format!("Closing price from {}", first_day.strftime("%B %Y")),
        HEIGHT + 30.0,
    );
    let name = format!("Closing price, {}", sign(market.currency()));
    legend(pages, &name, !averages.is_empty());
    let values = || closes.iter().chain(&averages).map(|(_, value)| *value);
    let low = values().fold(f64::INFINITY, f64::min);
    let high = values().fold(f64::NEG_INFINITY, f64::max);
    let (from, step, count) = scale(low, high);
    let to = from + step * count as f64;

    let label = |value: f64| {
        let places = if step < 1.0 { 2 } else { 0 };
        market
            .digits()
            .group(Decimal::try_from(value).unwrap_or_default(), places)
    };
    let labels: Vec<String> = (0..=count).map(|i| label(from + step * i as f64)).collect();
    let widest = labels
        .iter()
        .map(|text| pages.fonts.width(text, SIZE, Weight::Regular));
    let left = LEFT + widest.fold(0.0, f32::max) + 6.0;
    let price = market.digits().group(last.close, 2);
    let right = RIGHT - pages.fonts.width(&price, SIZE + 1.0, Weight::Bold) - 8.0;
    let (top, bottom) = (pages.y + 10.0, pages.y + 10.0 + HEIGHT);

    let height = |value: f64| bottom - ((value - from) / (to - from)) as f32 * HEIGHT;
    let days = |day: Date| (day - first_day).get_days() as f32;
    let whole = days(last.day).max(1.0);
    let across = |day: Date| left + days(day) / whole * (right - left);

    for (index, text) in labels.iter().enumerate() {
        let y = height(from + step * index as f64);
        let points = vec![(left, y), (right, y)];
        pages.draw(Mark::Line {
            points,
            width: 0.4,
            color: LINE,
        });
        pages.y = y + 2.6;
        pages.text_to(left - 6.0, text, SIZE, Weight::Regular, GREY);
    }
    pages.y = bottom + 11.0;
    for (day, text) in ticks(first_day, last.day) {
        let width = pages.fonts.width(&text, SIZE, Weight::Regular);
        let x = across(day);
        if x + width <= right {
            pages.text(x, &text, SIZE, Weight::Regular, GREY);
            let points = vec![(x, bottom), (x, bottom + 3.0)];
            pages.draw(Mark::Line {
                points,
                width: 0.4,
                color: GREY,
            });
        }
    }

    for part in without_gaps(closes) {
        let line: Vec<_> = part.iter().map(|(d, v)| (across(*d), height(*v))).collect();
        // An area stands for an amount, so it has to start at zero.
        if let (Some(first), Some(last), true) = (line.first(), line.last(), from == 0.0) {
            let mut area = line.clone();
            area.extend([(last.0, bottom), (first.0, bottom)]);
            pages.draw(Mark::Shape {
                points: area,
                color: BLUE,
                opacity: 0.1,
            });
        }
        pages.draw(Mark::Line {
            points: line,
            width: 1.2,
            color: BLUE,
        });
    }
    for part in without_gaps(&averages) {
        pages.draw(Mark::Line {
            points: part.iter().map(|(d, v)| (across(*d), height(*v))).collect(),
            width: 1.2,
            color: ORANGE,
        });
    }
    let end = closes.last().map_or(bottom, |(_, value)| height(*value));
    for (radius, color) in [(4.0, (255, 255, 255)), (2.8, BLUE)] {
        pages.draw(Mark::Shape {
            points: circle(right, end, radius),
            color,
            opacity: 1.0,
        });
    }
    pages.y = end.clamp(top + 4.0, bottom) + 3.0;
    pages.text_to(RIGHT, &price, SIZE + 1.0, Weight::Bold, INK);
    pages.y = bottom + 16.0;
}

/// Names the two lines, at the right end of the heading.
fn legend(pages: &mut Pages, closes: &str, average: bool) {
    let y = pages.y;
    pages.y = y - 4.0;
    let mut right = RIGHT;
    let average = average.then_some(("Average of 200 days", ORANGE));
    for (name, color) in average.into_iter().chain([(closes, BLUE)]) {
        pages.text_to(right, name, SIZE, Weight::Regular, GREY);
        let x = right - pages.fonts.width(name, SIZE, Weight::Regular) - 5.0;
        let points = vec![(x - 14.0, y - 6.5), (x, y - 6.5)];
        pages.draw(Mark::Line {
            points,
            width: 1.6,
            color,
        });
        right = x - 28.0;
    }
    pages.y = y;
}

/// Round steps that cover the values: the first value, the step and how many.
fn scale(low: f64, high: f64) -> (f64, f64, usize) {
    let span = (high - low).max(high.abs() * 0.02).max(0.01);
    let rough = span / 4.0;
    let unit = 10_f64.powf(rough.log10().floor());
    let steps = [1.0, 2.0, 2.5, 5.0, 10.0].map(|step| step * unit);
    let step = steps
        .into_iter()
        .find(|step| *step >= rough)
        .unwrap_or(10.0 * unit);
    let from = (low / step).floor() * step;
    let count = ((high - from) / step).ceil().max(1.0);
    (from, step, count as usize)
}

/// The start of each year, or of every second month when there is less than a
/// year and a half.
fn ticks(first: Date, last: Date) -> Vec<(Date, String)> {
    let long = first.saturating_add(18.months()) < last;
    let (step, format) = if long {
        (12.months(), "%Y")
    } else {
        (2.months(), "%b %Y")
    };
    let start = if long {
        Date::constant(first.year(), 1, 1)
    } else {
        first.first_of_month()
    };
    let days = start.series(step).take_while(|day| *day <= last);
    days.filter(|day| *day >= first)
        .map(|day| (day, day.strftime(format).to_string()))
        .collect()
}

fn without_gaps(points: &[(Date, f64)]) -> impl Iterator<Item = &[(Date, f64)]> {
    points.chunk_by(|(a, _), (b, _)| (*b - *a).get_days() <= LONGEST_GAP)
}

pub fn circle(x: f32, y: f32, radius: f32) -> Vec<(f32, f32)> {
    let angle = |step: u8| f32::from(step) * std::f32::consts::TAU / 32.0;
    (0..32)
        .map(|step| {
            (
                x + radius * angle(step).cos(),
                y + radius * angle(step).sin(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_is_round_and_covers_everything() {
        for (low, high) in [
            (1186.0, 1609.5),
            (0.2, 0.25),
            (5.0, 5.0),
            (99_000.0, 151_000.0),
        ] {
            let (from, step, count) = scale(low, high);
            assert!(from <= low && from + step * count as f64 >= high * 0.999_999);
            assert!(
                (1..=6).contains(&count),
                "{low} to {high}: {count} steps of {step}"
            );
        }
        assert_eq!(scale(1186.0, 1609.5), (1000.0, 200.0, 4));
    }

    #[test]
    fn a_line_stops_where_there_are_no_prices() {
        let day = |raw: &str| -> Date { raw.parse().unwrap() };
        let points = [
            (day("2026-01-01"), 1.0),
            (day("2026-01-02"), 1.0),
            (day("2026-03-02"), 2.0),
        ];
        assert_eq!(without_gaps(&points).count(), 2);
    }
}
