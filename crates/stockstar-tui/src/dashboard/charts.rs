//! The third screen: price, fall from the highest price, revenue and profit.

use jiff::{ToSpan, civil::Date};
use ratatui::{
    Frame,
    crossterm::event::KeyCode,
    layout::{Constraint, Layout, Rect},
    style::{Style, Stylize},
    symbols::{self, Marker},
    text::{Line, Span},
    widgets::{Axis, Chart, Dataset, GraphType, Paragraph},
};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use stockstar_core::DailyBar;

use super::{
    company::{Company, Point, Year},
    mouse::{Spot, Spots},
    overview::{unit, year_name},
    theme::{self, Tone, heading, panel},
};
use crate::format::{price, sign};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Range {
    OneYear,
    #[default]
    ThreeYears,
    Everything,
}

#[derive(Default)]
pub struct Charts {
    range: Range,
    /// How many trading days before the last one the pointer stands.
    pub cursor: Option<usize>,
}

impl Charts {
    pub fn act_on(&mut self, key: KeyCode, company: &Company) {
        let first = first_shown(&company.bars, self.range);
        let most = (company.bars.len() - first).saturating_sub(1);
        let back = self.cursor.unwrap_or(0);
        match key {
            KeyCode::Char('y') => self.range = Range::OneYear,
            KeyCode::Char('t') => self.range = Range::ThreeYears,
            KeyCode::Char('m') => self.range = Range::Everything,
            KeyCode::Left => self.cursor = Some((back + 1).min(most)),
            KeyCode::PageUp => self.cursor = Some((back + 20).min(most)),
            KeyCode::Right => self.cursor = back.checked_sub(1),
            KeyCode::PageDown => self.cursor = back.checked_sub(20),
            KeyCode::Home => self.cursor = Some(most),
            KeyCode::End => self.cursor = None,
            _ => {}
        }
        // A shorter range may no longer hold the day.
        let first = first_shown(&company.bars, self.range);
        let most = (company.bars.len() - first).saturating_sub(1);
        self.cursor = self.cursor.map(|back| back.min(most));
    }

    /// Moves the pointer to the day at a column of the chart in `area`.
    pub fn point_at(&mut self, column: u16, area: Rect, company: &Company) {
        let bars = &company.bars[first_shown(&company.bars, self.range)..];
        let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
            return;
        };
        // The outer columns are the first and the last day.
        let end = area.width.saturating_sub(1).max(1);
        let place = column.saturating_sub(area.x).min(end);
        let day = days_between(first.day, last.day) * f64::from(place) / f64::from(end);
        // There is no price on some days, so the closest one counts.
        let after = bars.partition_point(|bar| days_between(first.day, bar.day) < day);
        let after = after.min(bars.len() - 1);
        let before = after.saturating_sub(1);
        let away = |place: usize| (days_between(first.day, bars[place].day) - day).abs();
        let closest = if away(before) < away(after) {
            before
        } else {
            after
        };
        self.cursor = Some(bars.len() - 1 - closest);
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, company: &Company, spots: &mut Spots) {
        let results = if area.height >= 20 && !company.years.is_empty() {
            u16::try_from(company.years.len()).unwrap_or(0) + 2
        } else {
            0
        };
        let falls = if area.height - results >= 18 { 8 } else { 0 };
        let [prices, falls, results] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(falls),
            Constraint::Length(results),
        ])
        .areas(area);
        let first = first_shown(&company.bars, self.range);
        let shown = Shown {
            company,
            bars: &company.bars[first..],
            points: &company.points[first..],
            cursor: self
                .cursor
                .and_then(|back| (company.bars.len() - first).checked_sub(back + 1)),
        };
        shown.draw_prices(frame, prices, spots);
        if falls.height > 0 {
            shown.draw_falls(frame, falls, spots);
        }
        if results.height > 0 {
            draw_results(frame, results, company);
        }
    }
}

fn first_shown(bars: &[DailyBar], range: Range) -> usize {
    let years = match range {
        Range::OneYear => 1,
        Range::ThreeYears => 3,
        Range::Everything => return 0,
    };
    let Some(last) = bars.last() else {
        return 0;
    };
    let start = last.day.saturating_sub(years.years());
    bars.partition_point(|bar| bar.day < start)
}

/// The days in the chosen range.
struct Shown<'a> {
    company: &'a Company,
    bars: &'a [DailyBar],
    points: &'a [Point],
    /// The day that the pointer stands on.
    cursor: Option<usize>,
}

impl Shown<'_> {
    fn draw_prices(&self, frame: &mut Frame, area: Rect, spots: &mut Spots) {
        let company = self.company;
        let Some(last) = self.bars.last() else {
            let block = panel(heading(company.name()));
            let text = Line::styled(
                "No prices are stored; press r to fetch them",
                theme::quiet(),
            );
            frame.render_widget(Paragraph::new(text).block(block), area);
            return;
        };
        let market = company.market();
        let sign = sign(market.currency());
        let place = self.cursor.unwrap_or(self.bars.len() - 1);
        let (bar, point) = (&self.bars[place], self.points[place]);
        let mut title = heading(format!("{}  ", company.listing.symbol));
        title.push_span(Span::from(format!("{sign}{}", price(bar.close, market))).bold());
        let day = if self.cursor.is_some() || last.day == bar.day {
            bar.day.strftime("  %d %b %Y  ").to_string()
        } else {
            "  ".to_owned()
        };
        title.push_span(Span::styled(day, theme::quiet()));
        title.push_span(Span::styled("━ price  ", theme::blue()));
        let average = match (self.cursor, point.average) {
            (Some(_), Some(value)) => {
                let value = Decimal::try_from(value).unwrap_or_default();
                format!("━ 200-day average {sign}{}", price(value, market))
            }
            _ => "━ 200-day average".to_owned(),
        };
        title.push_span(Span::styled(average, theme::gold()));
        let mut block = panel(title);
        if let Some(jump) = company.jump.filter(|jump| *jump == self.bars[0].day) {
            let since =
                jump.strftime("earlier prices are on another scale, as before a split on %d %b %Y");
            block = block.title_bottom(Line::styled(format!(" {since} "), theme::quiet()));
        }

        let days = |day: Date| days_between(self.bars[0].day, day);
        let closes: Vec<(f64, f64)> = self
            .bars
            .iter()
            .zip(self.points)
            .map(|(bar, point)| (days(bar.day), point.close))
            .collect();
        let averages: Vec<(f64, f64)> = self
            .bars
            .iter()
            .zip(self.points)
            .filter_map(|(bar, point)| Some((days(bar.day), point.average?)))
            .collect();
        let values = closes.iter().chain(&averages).map(|(_, value)| *value);
        let lowest = values.clone().fold(f64::INFINITY, f64::min);
        let highest = values.fold(f64::NEG_INFINITY, f64::max);
        let (low, middle, high) = scale(lowest, highest);
        let places = if high - low < 4.0 { 2 } else { 0 };
        let label = |value: f64| {
            let value = Decimal::try_from(value).unwrap_or_default();
            market.digits().group(value, places)
        };
        let pointer = self.pointer(low, high);
        let mut lines = vec![line(&averages, theme::gold()), line(&closes, theme::blue())];
        lines.extend(pointer.as_ref().map(|ends| line(ends, theme::page())));
        let chart = Chart::new(lines)
            .block(block)
            .x_axis(self.days_axis())
            .y_axis(value_axis(
                [low, high],
                [label(low), label(middle), label(high)],
            ));
        frame.render_widget(chart, area);
        add_graph(frame, area, spots);
    }

    fn draw_falls(&self, frame: &mut Frame, area: Rect, spots: &mut Spots) {
        let mut title = heading("Fall from the highest price so far");
        let Some(first) = self.bars.first() else {
            frame.render_widget(panel(title), area);
            return;
        };
        if let Some(place) = self.cursor {
            let fall = format!("  {:.1}%", self.points[place].fall);
            title.push_span(Span::styled(fall, Tone::Bad.style()));
        }
        let falls: Vec<(f64, f64)> = self
            .bars
            .iter()
            .zip(self.points)
            .map(|(bar, point)| (days_between(first.day, bar.day), point.fall))
            .collect();
        let worst = falls.iter().map(|(_, fall)| *fall).fold(0.0, f64::min);
        let low = (worst / 10.0).floor().min(-1.0) * 10.0;
        let worst = Line::styled(format!(" worst {worst:.1}% "), Tone::Bad.style());
        let pointer = self.pointer(low, 0.0);
        let mut lines = vec![line(&falls, Tone::Bad.style())];
        lines.extend(pointer.as_ref().map(|ends| line(ends, theme::page())));
        let labels = [format!("{low:.0}%"), "0%".to_owned()];
        let chart = Chart::new(lines)
            .block(panel(title).title_top(worst.right_aligned()))
            .x_axis(self.days_axis())
            .y_axis(value_axis([low, 0.0], labels));
        frame.render_widget(chart, area);
        add_graph(frame, area, spots);
    }

    /// The two ends of an upright line at the chosen day.
    fn pointer(&self, low: f64, high: f64) -> Option<[(f64, f64); 2]> {
        let day = days_between(self.bars[0].day, self.bars[self.cursor?].day);
        Some([(day, low), (day, high)])
    }

    fn days_axis(&self) -> Axis<'static> {
        let (first, last) = match self.bars {
            [first, .., last] => (first.day, last.day),
            _ => return Axis::default().bounds([0.0, 1.0]),
        };
        let span = days_between(first, last);
        let middle = first.saturating_add(((span / 2.0) as i64).days());
        let name = |day: Date| Span::styled(day.strftime("%b %Y").to_string(), theme::quiet());
        Axis::default()
            .bounds([0.0, span])
            .labels([first, middle, last].map(name))
            .style(theme::lines())
    }
}

/// Notes where the lines of a chart are. The labels beside them have different
/// widths, so the axis that was drawn tells where they begin.
fn add_graph(frame: &mut Frame, area: Rect, spots: &mut Spots) {
    let inner = panel("").inner(area);
    let buffer = frame.buffer_mut();
    let is_axis = |x: &u16| buffer[(*x, inner.y)].symbol() == symbols::line::VERTICAL;
    if inner.height > 0
        && let Some(axis) = (inner.left()..inner.right()).find(is_axis)
    {
        let x = axis + 1;
        let width = inner.right() - x;
        spots.add(Rect { x, width, ..inner }, Spot::Chart);
    }
}

fn line<'a>(points: &'a [(f64, f64)], style: Style) -> Dataset<'a> {
    Dataset::default()
        .marker(Marker::Braille)
        .graph_type(GraphType::Line)
        .style(style)
        .data(points)
}

fn value_axis<const N: usize>(bounds: [f64; 2], labels: [String; N]) -> Axis<'static> {
    Axis::default()
        .bounds(bounds)
        .labels(labels.map(|label| Span::styled(label, theme::quiet())))
        .style(theme::lines())
}

fn days_between(first: Date, day: Date) -> f64 {
    let span = first.until(day).map(|span| span.get_days());
    f64::from(span.unwrap_or_default())
}

/// Three round values that have all others between them.
fn scale(lowest: f64, highest: f64) -> (f64, f64, f64) {
    let span = (highest - lowest).max(highest.abs() * 0.01).max(0.01);
    let power = 10_f64.powf((span / 2.0).log10().floor());
    for step in [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 20.0] {
        let round = if step < 10.0 { power } else { 10.0 * power };
        let (low, step) = ((lowest / round).floor() * round, step * power);
        if low + 2.0 * step >= highest {
            return (low, low + step, low + 2.0 * step);
        }
    }
    (lowest, (lowest + highest) / 2.0, highest)
}

fn draw_results(frame: &mut Frame, area: Rect, company: &Company) {
    let [left, right] = Layout::horizontal([Constraint::Fill(1); 2]).areas(area);
    let Some(latest) = company.years.last() else {
        return;
    };
    let (_, unit) = unit(latest.currency);
    let sales = match company.figures.iter().any(is_interest) {
        true => "Interest earned",
        false => "Revenue",
    };
    draw_bars(
        frame,
        left,
        company,
        &format!("{sales}, {unit}"),
        |year| year.sales,
        |_| theme::blue(),
    );
    let title = format!("Net profit or loss, {unit}");
    draw_bars(
        frame,
        right,
        company,
        &title,
        |year| year.profit,
        |value| {
            let tone = if value.is_sign_negative() {
                Tone::Bad
            } else {
                Tone::Good
            };
            tone.style()
        },
    );
}

fn is_interest(stored: &stockstar_core::StoredFigure) -> bool {
    stored.figure.metric == stockstar_core::Metric::InterestEarned
}

/// One bar for each year, all from the same start, with the amount beside it.
fn draw_bars(
    frame: &mut Frame,
    area: Rect,
    company: &Company,
    title: &str,
    take: fn(&Year) -> Option<Decimal>,
    style: fn(Decimal) -> Style,
) {
    let block = panel(heading(title));
    let inner = block.inner(area);
    let digits = company.market().digits();
    let values = company.years.iter().filter_map(take);
    let largest = values.map(|value| value.abs()).max().unwrap_or_default();
    let names: Vec<String> = company.years.iter().map(year_name).collect();
    let name_width = names.iter().map(String::len).max().unwrap_or(0);
    let amounts: Vec<Option<(Decimal, String)>> = company
        .years
        .iter()
        .map(|year| {
            let value = take(year)?;
            let amount = digits.group(value / unit(year.currency).0, 0);
            let loss = if value.is_sign_negative() {
                " loss"
            } else {
                ""
            };
            Some((value, amount + loss))
        })
        .collect();
    let amount_width = amounts.iter().flatten().map(|(_, text)| text.len()).max();
    let room = usize::from(inner.width)
        .saturating_sub(name_width + amount_width.unwrap_or(0) + 4)
        .max(1);
    let lines = names.into_iter().zip(amounts).map(|(name, amount)| {
        let name = Span::styled(format!("{name:<name_width$}  "), theme::quiet());
        let Some((value, text)) = amount else {
            return Line::from(vec![name, Span::styled("not stored", theme::quiet())]);
        };
        let part = value
            .abs()
            .checked_div(largest)
            .and_then(|part| part.to_f64());
        let bar = eighths(part.unwrap_or(0.0) * room as f64);
        let is_loss = value.is_sign_negative();
        let amount = Span::styled(
            format!("  {text}"),
            if is_loss { style(value) } else { theme::page() },
        );
        Line::from(vec![name, Span::styled(bar, style(value)), amount])
    });
    frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()).block(block), area);
}

/// A bar that is exact to an eighth of a letter.
fn eighths(length: f64) -> String {
    let parts = (length * 8.0).round().max(1.0) as usize;
    let mut bar = "█".repeat(parts / 8);
    let rest = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    bar.push_str(rest[parts % 8]);
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_is_round_and_holds_all_values() {
        let labels = |lowest, highest| {
            let (low, middle, high) = scale(lowest, highest);
            format!("{low:.2} {middle:.2} {high:.2}")
        };
        assert_eq!(labels(612.0, 1071.0), "600.00 850.00 1100.00");
        assert_eq!(labels(142.0, 237.0), "140.00 190.00 240.00");
        assert_eq!(labels(0.61, 0.79), "0.60 0.70 0.80");
        for (low, high) in [(1.0, 1.0), (0.0, 0.0), (43.1, 48.2), (9.99, 10_001.0)] {
            let (bottom, middle, top) = scale(low, high);
            assert!(bottom <= low && high <= top && bottom < middle && middle < top);
        }
    }

    #[test]
    fn bars_are_exact_to_an_eighth() {
        assert_eq!(eighths(2.0), "██");
        assert_eq!(eighths(1.5), "█▌");
        // Something is always there to see.
        assert_eq!(eighths(0.0), "▏");
    }
}
