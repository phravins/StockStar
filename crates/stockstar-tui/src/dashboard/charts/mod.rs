//! The third screen: the price as candles or as a line, with its volume and
//! studies, and the results by year. Everything is drawn from the exact stored
//! prices, and the mouse acts on what was drawn last.

mod candles;
mod results;
mod scale;
mod studies;

use std::ops::Range as Span;

use candles::{Candle, Step, gather};
use jiff::{ToSpan, civil::Date};
use ratatui::{
    Frame,
    buffer::Buffer,
    crossterm::event::KeyCode,
    layout::{Constraint, Layout, Rect},
    style::{Style, Stylize},
    text::{Line, Span as Text},
    widgets::Paragraph,
};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use scale::{Dots, Scale, places};
use stockstar_core::{DailyBar, rating::since_last_jump};
use studies::{AVERAGES, Mark, STRENGTH_DAYS, marks};
pub use studies::{Point, points};

use super::{
    Beyond,
    company::{Company, percent_change},
    mouse::{Spot, Spots},
    theme::{self, Tone, heading, panel},
    today,
    words::signed,
};
use crate::format::{price, sign};

/// The shortest part of the time that can be looked at, in trading days.
const FEWEST_DAYS: usize = 5;
/// The most columns that one candle takes up.
const WIDEST: u16 = 9;

/// The last part of the stored time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Range {
    OneMonth,
    ThreeMonths,
    SixMonths,
    #[default]
    OneYear,
    ThreeYears,
    FiveYears,
    Everything,
}

impl Range {
    pub const ALL: [(Self, &'static str); 7] = [
        (Self::OneMonth, "1M"),
        (Self::ThreeMonths, "3M"),
        (Self::SixMonths, "6M"),
        (Self::OneYear, "1Y"),
        (Self::ThreeYears, "3Y"),
        (Self::FiveYears, "5Y"),
        (Self::Everything, "All"),
    ];

    /// The first of its days.
    fn start(self, bars: &[DailyBar]) -> usize {
        let months = match self {
            Self::OneMonth => 1,
            Self::ThreeMonths => 3,
            Self::SixMonths => 6,
            Self::OneYear => 12,
            Self::ThreeYears => 36,
            Self::FiveYears => 60,
            Self::Everything => return 0,
        };
        let Some(last) = bars.last() else {
            return 0;
        };
        let before = last.day.saturating_sub(months.months());
        bars.partition_point(|bar| bar.day <= before)
            .min(bars.len() - 1)
    }

    /// The next longer or shorter one.
    fn step(self, is_longer: bool) -> Self {
        let place = Self::ALL.iter().position(|(range, _)| *range == self);
        let place = place.unwrap_or_default();
        let next = match is_longer {
            true => (place + 1).min(Self::ALL.len() - 1),
            false => place.saturating_sub(1),
        };
        Self::ALL[next].0
    }
}

/// Which days are on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    /// A range that ends today. It grows with the prices that arrive.
    Last(Range),
    /// So many days, and so many later ones that are not shown.
    Days { count: usize, later: usize },
}

/// Which averages are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Averages {
    #[default]
    Longest,
    All,
    None,
}

/// What the left mouse button took hold of.
#[derive(Debug, Clone, Copy)]
struct Hold {
    column: u16,
    days: (usize, usize),
    cursor: Option<Date>,
    has_moved: bool,
}

/// What was drawn last, for the mouse.
#[derive(Debug, Default)]
struct Seen {
    area: Rect,
    /// The middle column and the days of each candle.
    candles: Vec<(u16, Date, Date)>,
    /// Whether there was room for them.
    strength: bool,
    fall: bool,
}

pub struct Charts {
    view: View,
    /// What another company starts with.
    range: Range,
    /// The shortest time that a candle stands for.
    step: Step,
    is_line: bool,
    averages: Averages,
    has_strength: bool,
    has_fall: bool,
    /// Which of the two goes first when there is no room for both.
    is_fall_first: bool,
    in_percent: bool,
    /// The day that the cross-hair stands on.
    pub cursor: Option<Date>,
    /// Where measuring began. It ends at the cross-hair.
    anchor: Option<Date>,
    hold: Option<Hold>,
    seen: Seen,
}

impl Default for Charts {
    fn default() -> Self {
        let range = Range::default();
        Self {
            view: View::Last(range),
            range,
            step: Step::default(),
            is_line: false,
            averages: Averages::default(),
            has_strength: false,
            has_fall: true,
            is_fall_first: false,
            in_percent: false,
            cursor: None,
            anchor: None,
            hold: None,
            seen: Seen::default(),
        }
    }
}

impl Charts {
    /// Another company begins with its latest days.
    pub fn start_anew(&mut self) {
        self.view = View::Last(self.range);
        self.cursor = None;
        self.anchor = None;
        self.hold = None;
    }

    /// Takes the cross-hair away, and tells whether there was one.
    pub fn clear(&mut self) -> bool {
        self.anchor = None;
        self.cursor.take().is_some()
    }

    pub fn show(&mut self, range: Range) {
        self.range = range;
        self.view = View::Last(range);
    }

    fn window(&self, bars: &[DailyBar]) -> Span<usize> {
        match self.view {
            View::Last(range) => range.start(bars)..bars.len(),
            View::Days { count, later } => {
                let end = bars.len().saturating_sub(later).max(1).min(bars.len());
                end.saturating_sub(count.max(1))..end
            }
        }
    }

    /// Shows these days, or the closest ones that there are.
    fn show_days(&mut self, start: i64, count: usize, all: usize) {
        let count = count.clamp(FEWEST_DAYS.min(all), all);
        let most = i64::try_from(all - count).unwrap_or(0);
        let start = usize::try_from(start.clamp(0, most)).unwrap_or(0);
        self.view = View::Days {
            count,
            later: all - count - start,
        };
    }

    fn move_by(&mut self, days: i64, bars: &[DailyBar]) {
        let window = self.window(bars);
        let start = i64::try_from(window.start).unwrap_or(0) + days;
        self.show_days(start, window.len(), bars.len());
    }

    /// Shows fewer or more days. What is under the mouse stays there, and
    /// without the mouse what is at the cross-hair or at the right edge.
    pub fn zoom(&mut self, is_closer: bool, column: Option<u16>, company: &Company) {
        let bars = &company.bars;
        let window = self.window(bars);
        if bars.is_empty() {
            return;
        }
        let count = window.len();
        let next = match is_closer {
            true => (count * 4 / 5).min(count.saturating_sub(1)),
            false => (count * 5 / 4).max(count + 1),
        };
        let next = next.clamp(FEWEST_DAYS.min(bars.len()), bars.len());
        let area = self.seen.area;
        let column = column.or_else(|| {
            let cursor = self.cursor?;
            let mut candles = self.seen.candles.iter();
            candles.find(|(_, _, last)| *last >= cursor).map(|c| c.0)
        });
        let part = match column {
            Some(column) if area.width > 1 => {
                let column = column.clamp(area.x, area.right() - 1) - area.x;
                (f64::from(column) + 0.5) / f64::from(area.width)
            }
            _ => 1.0,
        };
        let gone = (count as f64 - next as f64) * part;
        let start = i64::try_from(window.start).unwrap_or(0) + gone.round() as i64;
        self.show_days(start, next, bars.len());
    }

    pub fn act_on(&mut self, key: KeyCode, company: &Company) {
        let bars = &company.bars;
        if bars.is_empty() {
            return;
        }
        let page = i64::try_from(self.window(bars).len() / 2)
            .unwrap_or(1)
            .max(1);
        match key {
            KeyCode::Char('y') => self.show(Range::OneYear),
            KeyCode::Char('t') => self.show(Range::ThreeYears),
            KeyCode::Char('0') => self.show(Range::Everything),
            KeyCode::Char(']') => self.show(self.range.step(true)),
            KeyCode::Char('[') => self.show(self.range.step(false)),
            KeyCode::Char('+' | '=') => self.zoom(true, None, company),
            KeyCode::Char('-') => self.zoom(false, None, company),
            KeyCode::Char('c') => self.is_line = !self.is_line,
            KeyCode::Char('d') => self.set_step(Step::Day, bars),
            KeyCode::Char('w') => self.set_step(Step::Week, bars),
            KeyCode::Char('m') => self.set_step(Step::Month, bars),
            KeyCode::Char('a') => {
                self.averages = match self.averages {
                    Averages::Longest => Averages::All,
                    Averages::All => Averages::None,
                    Averages::None => Averages::Longest,
                }
            }
            // What is on and has no room takes the place of the other one.
            KeyCode::Char('i') => {
                self.has_strength = !self.seen.strength;
                self.is_fall_first = !self.has_strength;
            }
            KeyCode::Char('f') => {
                self.has_fall = !self.seen.fall;
                self.is_fall_first = self.has_fall;
            }
            KeyCode::Char('g') => self.in_percent = !self.in_percent,
            KeyCode::Char('x') => {
                if self.cursor.is_none() {
                    self.cursor = self.seen.candles.last().map(|candle| candle.2);
                }
                self.anchor = match self.anchor {
                    Some(_) => None,
                    None => self.cursor,
                };
            }
            KeyCode::Left => self.walk(-1, bars),
            KeyCode::Right => self.walk(1, bars),
            KeyCode::PageUp => self.move_by(-page, bars),
            KeyCode::PageDown => self.move_by(page, bars),
            KeyCode::Home => self.cursor = self.seen.candles.first().map(|candle| candle.2),
            KeyCode::End => {
                self.clear();
                let count = self.window(bars).len();
                if matches!(self.view, View::Days { .. }) {
                    self.view = View::Days { count, later: 0 };
                }
            }
            _ => {}
        }
    }

    /// One candle for this time. When there is no room for all of them, only
    /// the last ones are shown.
    fn set_step(&mut self, step: Step, bars: &[DailyBar]) {
        self.step = step;
        let most = usize::from(self.seen.area.width);
        let window = self.window(bars);
        if most > 0 && !self.is_line && step.count(&bars[window.clone()]) > most {
            let start = window.start + step.start_of_last(&bars[window.clone()], most);
            let first = i64::try_from(start).unwrap_or(0);
            self.show_days(first, window.end - start, bars.len());
        }
    }

    /// Moves the cross-hair by one candle, and the days with it at the edges.
    fn walk(&mut self, by: i64, bars: &[DailyBar]) {
        let candles = &self.seen.candles;
        let Some(cursor) = self.cursor else {
            self.cursor = candles.last().map(|candle| candle.2);
            return;
        };
        let place = candles.iter().position(|(_, _, last)| *last >= cursor);
        let place = place.unwrap_or(candles.len().saturating_sub(1));
        let next = place.checked_add_signed(by as isize);
        if let Some((_, _, last)) = next.and_then(|next| candles.get(next)) {
            self.cursor = Some(*last);
            return;
        }
        let window = self.window(bars);
        let beyond = match by {
            ..0 => window.start.checked_sub(1),
            _ => Some(window.end).filter(|end| *end < bars.len()),
        };
        if let Some(day) = beyond.and_then(|place| bars.get(place)) {
            self.cursor = Some(day.day);
            let step = self.step.that_fits(&bars[window], candles.len().max(1));
            let days = gather(bars, beyond.map_or(0..0, |place| place..place + 1), step);
            let days = days.first().map_or(1, |candle| candle.days.len());
            self.move_by(by * i64::try_from(days).unwrap_or(1), bars);
        }
    }

    /// The last day of the candle at a column of the screen.
    fn day_at(&self, column: u16) -> Option<Date> {
        let candles = &self.seen.candles;
        let after = candles.partition_point(|(middle, _, _)| *middle < column);
        let around = [after.checked_sub(1), Some(after)].into_iter().flatten();
        let around = around.filter_map(|place| candles.get(place));
        let closest = around.min_by_key(|(middle, _, _)| middle.abs_diff(column));
        closest.map(|(_, _, last)| *last)
    }

    /// The left button goes down: the cross-hair comes here.
    pub fn press(&mut self, column: u16, company: &Company) {
        let window = self.window(&company.bars);
        self.hold = Some(Hold {
            column,
            days: (window.start, window.len()),
            cursor: self.cursor,
            has_moved: false,
        });
        self.anchor = None;
        self.cursor = self.day_at(column);
    }

    /// The left button is held and the mouse moves: the days move with it.
    pub fn drag(&mut self, column: u16, company: &Company) -> bool {
        let Some(hold) = &mut self.hold else {
            return false;
        };
        if column == hold.column && !hold.has_moved {
            return false;
        }
        if !hold.has_moved {
            // It was no click, so the cross-hair stays where it was.
            hold.has_moved = true;
            self.cursor = hold.cursor;
        }
        let (start, count) = hold.days;
        let columns = f64::from(hold.column) - f64::from(column);
        let days = columns * count as f64 / f64::from(self.seen.area.width.max(1));
        let start = i64::try_from(start).unwrap_or(0) + days.round() as i64;
        self.show_days(start, count, company.bars.len());
        true
    }

    pub fn release(&mut self) {
        self.hold = None;
    }

    /// The right button goes down: measuring begins here.
    pub fn measure_from(&mut self, column: u16) {
        self.cursor = self.day_at(column);
        self.anchor = self.cursor;
    }

    /// Measuring ends here, for now.
    pub fn measure_to(&mut self, column: u16) -> bool {
        let is_measuring = self.anchor.is_some();
        if is_measuring {
            self.cursor = self.day_at(column);
        }
        is_measuring
    }

    pub fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        company: &Company,
        beyond: &Beyond,
        spots: &mut Spots,
    ) {
        let height = match company.years.len() {
            0 => 0,
            _ if area.height < 24 => 0,
            years => u16::try_from(years).unwrap_or(0) + 2,
        };
        let [chart, by_year] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(height)]).areas(area);
        self.seen = Seen::default();
        if company.bars.is_empty() {
            let text = match beyond.prices_coming {
                true => Line::styled("Prices are on their way", theme::gold()),
                false => Line::styled(
                    "No prices are stored; press r to fetch them",
                    theme::quiet(),
                ),
            };
            let block = panel(heading(company.name()));
            frame.render_widget(Paragraph::new(text).block(block), chart);
        } else {
            self.draw_chart(frame, chart, company, beyond, spots);
        }
        if height > 0 {
            results::draw(frame, by_year, company);
        }
    }

    fn draw_chart(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        company: &Company,
        beyond: &Beyond,
        spots: &mut Spots,
    ) {
        let inner = panel("").inner(area);
        let window = self.window(&company.bars);
        let picture = Picture::of(self, company, beyond, window, inner);
        let block = picture.frame(self, area.width);
        frame.render_widget(block, area);
        let [tools, texts, plot, volume, strength, fall, dates] = picture.rows;
        frame.render_widget(Paragraph::new(picture.texts(self, texts)), texts);
        let buffer = frame.buffer_mut();
        picture.draw_grid(buffer, plot);
        if self.averages != Averages::None {
            picture.draw_averages(buffer, plot, self.averages);
        }
        match self.is_line {
            true => picture.draw_line(buffer, plot),
            false => picture.draw_candles(buffer, plot),
        }
        picture.draw_volume(buffer, volume);
        picture.draw_strength(buffer, strength);
        picture.draw_fall(buffer, fall);
        picture.draw_dates(buffer, dates);
        // The lines go through everything above the dates.
        let whole = Rect {
            height: dates.y - plot.y,
            ..plot
        };
        picture.draw_cross_hair(buffer, plot, whole);
        spots.add(whole, Spot::Chart);
        let candles = picture.candles.iter().zip(&picture.middles);
        let candles = candles.map(|(c, middle)| (plot.x + middle, c.first, c.last));
        self.seen = Seen {
            area: whole,
            candles: candles.collect(),
            strength: strength.height > 0,
            fall: fall.height > 0,
        };
        self.draw_tools(frame, tools, spots);
    }

    /// The line with the ranges and the switches, which can be clicked.
    fn draw_tools(&self, frame: &mut Frame, area: Rect, spots: &mut Spots) {
        let is_shown = |range: Range| self.view == View::Last(range);
        let mut tools: Vec<(String, String, bool, Spot)> = Range::ALL
            .into_iter()
            .map(|(range, name)| {
                let name = name.to_owned();
                (name.clone(), name, is_shown(range), Spot::Range(range))
            })
            .collect();
        let step = |step| self.step == step;
        let switches = [
            ('c', if self.is_line { "line" } else { "candles" }, true),
            ('d', "day", step(Step::Day)),
            ('w', "week", step(Step::Week)),
            ('m', "month", step(Step::Month)),
            ('a', "averages", self.averages != Averages::None),
            ('i', "RSI", self.seen.strength),
            ('f', "fall", self.seen.fall),
            ('g', "even %", self.in_percent),
        ];
        tools.extend(switches.map(|(key, name, is_on)| {
            let spot = Spot::Key(KeyCode::Char(key));
            (format!("{key} {name}"), key.to_string(), is_on, spot)
        }));
        let length = |tools: &[(String, String, bool, Spot)]| -> usize {
            tools
                .iter()
                .map(|(long, ..)| long.chars().count() + 2)
                .sum()
        };
        let is_long = length(&tools) <= usize::from(area.width) + 2;
        let mut x = area.x;
        for (long, short, is_on, spot) in tools {
            let text = if is_long { long } else { short };
            let width = u16::try_from(text.chars().count()).unwrap_or(0);
            let place = Rect { x, width, ..area }.intersection(area);
            let style = match is_on {
                true => theme::blue().bold(),
                false => theme::quiet(),
            };
            frame.render_widget(Text::styled(text, style), place);
            spots.add(place, spot);
            x = (x + width + 2).min(area.right());
        }
    }
}

/// Everything about the days on the screen that is drawn.
struct Picture<'a> {
    company: &'a Company,
    /// What one candle stands for here.
    step: Step,
    candles: Vec<Candle>,
    /// The stored days of the candles.
    days: Span<usize>,
    /// The middle column of each candle.
    middles: Vec<u16>,
    /// How many columns a candle takes up.
    body: u16,
    scale: Scale,
    marks: Vec<Mark>,
    cursor: Option<usize>,
    anchor: Option<usize>,
    /// From when the price of today is.
    as_of: Option<String>,
    /// The tools, the texts, the price, the volume, the strength, the fall and
    /// the dates. The columns to the right of them are for the values.
    rows: [Rect; 7],
    inner: Rect,
}

impl<'a> Picture<'a> {
    fn of(
        charts: &Charts,
        company: &'a Company,
        beyond: &Beyond,
        window: Span<usize>,
        inner: Rect,
    ) -> Self {
        let bars = &company.bars;
        let values = value_width(company, bars);
        let columns = inner.width.saturating_sub(values).max(1);
        let most = usize::from(columns);
        let step = match charts.is_line {
            // A line goes through every day, however many there are.
            true => charts.step,
            false => charts.step.that_fits(&bars[window.clone()], most),
        };
        let mut candles = gather(bars, window.clone(), step);
        let days =
            candles.first().map_or(0, |c| c.days.start)..candles.last().map_or(0, |c| c.days.end);
        let mut as_of = None;
        if let Some((bar, at)) = &beyond.today
            && step == Step::Day
            && window.end == bars.len()
            && (candles.len() < most || charts.is_line)
            && is_on_one_scale(company, bar)
        {
            candles.extend(Candle::of_today(bar, bars.len()));
            as_of = Some(today::as_of(*at));
        }
        let slot = f64::from(columns) / candles.len().max(1) as f64;
        let middles = (0..candles.len()).map(|place| ((place as f64 + 0.5) * slot) as u16);
        let middles = middles.map(|middle| middle.min(columns - 1)).collect();
        let body = match slot as u16 {
            0..4 => 1,
            // An odd number, so that the wick is in the middle.
            wide => ((wide - 2) / 2 * 2 + 1).min(WIDEST),
        };
        let place = |day: Option<Date>| {
            let day = day?;
            let place = candles.iter().position(|candle| candle.last >= day);
            place.filter(|place| *place > 0 || candles[0].holds(day))
        };
        let (cursor, anchor) = (place(charts.cursor), place(charts.anchor));
        let mut picture = Self {
            company,
            step,
            days,
            middles,
            body,
            scale: Scale::exactly(0.0, 1.0),
            marks: marks(company),
            cursor,
            anchor: anchor.filter(|_| cursor.is_some()),
            as_of,
            rows: rows(charts, inner, columns),
            candles,
            inner,
        };
        picture.scale = picture.scale_of(charts);
        picture
    }

    fn points(&self) -> &'a [Point] {
        &self.company.points[self.days.clone()]
    }

    fn scale_of(&self, charts: &Charts) -> Scale {
        let float = |value: Decimal| value.to_f64().unwrap_or(0.0);
        let ends = self.candles.iter().map(|candle| match charts.is_line {
            true => [float(candle.close); 2],
            false => [float(candle.low), float(candle.high)],
        });
        let averages = self.points().iter().flat_map(|point| {
            let shown = shown(charts.averages);
            shown.filter_map(|(which, _)| point.averages[which].map(float))
        });
        let values: Vec<f64> = ends.flatten().chain(averages).collect();
        let lowest = values.iter().copied().fold(f64::INFINITY, f64::min);
        let highest = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        Scale::around(lowest, highest, charts.in_percent)
    }

    /// The column of each stored day, for lines that go through all of them.
    fn columns(&self) -> Vec<f64> {
        let slot = f64::from(self.rows[2].width) / self.candles.len().max(1) as f64;
        let candles = self.candles.iter().enumerate();
        let columns = candles.flat_map(|(place, candle)| {
            let count = candle.days.len();
            (0..count).map(move |day| {
                let part = (day as f64 + 0.5) / count as f64;
                (place as f64 + part) * slot
            })
        });
        columns.collect()
    }

    fn frame(&self, charts: &Charts, width: u16) -> ratatui::widgets::Block<'static> {
        let company = self.company;
        let market = company.market();
        let mut title = heading(format!("{}  ", company.listing.symbol));
        if let Some(last) = company.bars.last() {
            let close = format!("{}{}", sign(market.currency()), price(last.close, market));
            title.push_span(Text::from(close).bold());
            let day = last.day.strftime("  %d %b %Y").to_string();
            title.push_span(Text::styled(day, theme::quiet()));
        }
        let what = if charts.is_line {
            "one point"
        } else {
            "one candle"
        };
        let step = self.step.name();
        let count = company.market().digits().group(self.days.len().into(), 0);
        let (style, long, short) = if self.step > charts.step {
            let long = format!("{what} a {step}, as there is no room for {count} days");
            (theme::gold(), long, format!("{what} a {step}"))
        } else {
            let text = format!("{what} a {step}");
            (theme::quiet(), text.clone(), text)
        };
        let room = usize::from(width).saturating_sub(title.width() + 8);
        let note = if long.len() <= room { long } else { short };
        let mut block = panel(title);
        if note.len() <= room {
            let note = Line::styled(format!(" {note} "), style);
            block = block.title_top(note.right_aligned());
        }
        if let Some(jump) = company.jump
            && self.days.start == 0
        {
            let since =
                jump.strftime("earlier prices are on another scale, as before a split on %d %b %Y");
            block = block.title_bottom(Line::styled(format!(" {since} "), theme::quiet()));
        }
        block
    }

    /// What the cross-hair stands on, or the latest candle.
    fn texts(&self, charts: &Charts, area: Rect) -> Vec<Line<'static>> {
        let place = self.cursor.unwrap_or(self.candles.len().saturating_sub(1));
        let Some(candle) = self.candles.get(place) else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        if let Some(anchor) = self.anchor.filter(|anchor| *anchor != place) {
            lines.push(self.measured(anchor.min(place), anchor.max(place)));
        }
        lines.push(self.prices_of(candle, place, area.width));
        lines.push(self.studies_of(candle, charts));
        lines.truncate(usize::from(area.height));
        let fitted = lines.into_iter().map(|line| theme::fit(line, area.width));
        fitted.collect()
    }

    fn prices_of(&self, candle: &Candle, place: usize, width: u16) -> Line<'static> {
        let market = self.company.market();
        let day = match candle.first == candle.last {
            true => candle.last.strftime("%d %b %Y").to_string(),
            false => {
                let last = candle.last.strftime("%d %b %Y");
                format!("{} to {last}", candle.first.strftime("%d %b"))
            }
        };
        let values = [candle.open, candle.high, candle.low, candle.close];
        let mut names = ["open ", "high ", "low ", "close "];
        let volume = market.digits().group(Decimal::from(candle.volume), 0);
        let mut volume = format!("  volume {volume}");
        let before = place.checked_sub(1).map(|place| self.candles[place].close);
        let before = before.or_else(|| {
            let day = candle.days.start.checked_sub(1)?;
            Some(self.company.bars.get(day)?.close)
        });
        let change = before.and_then(|before| percent_change(before, candle.close));
        let line = |names: [&str; 4], volume: &str| {
            let mut line = Line::from(Text::from(day.clone()).bold());
            for (name, value) in names.into_iter().zip(values) {
                line.push_span(Text::styled(format!("  {name}"), theme::quiet()));
                line.push_span(price(value, market));
            }
            if let Some(change) = change {
                line.push_span(Text::styled(
                    format!("  {}", signed(change)),
                    of_change(change),
                ));
            }
            match &self.as_of {
                Some(as_of) if !candle.is_final => {
                    line.push_span(Text::styled(format!("  {as_of}"), theme::gold()));
                }
                _ => {}
            }
            line.push_span(Text::styled(volume.to_owned(), theme::quiet()));
            line
        };
        if line(names, &volume).width() > usize::from(width) {
            names = ["O ", "H ", "L ", "C "];
        }
        if line(names, &volume).width() > usize::from(width) {
            volume.clear();
        }
        line(names, &volume)
    }

    fn studies_of(&self, candle: &Candle, charts: &Charts) -> Line<'static> {
        let market = self.company.market();
        let mut line = Line::default();
        let last = candle.days.end.checked_sub(1);
        let last = last.filter(|_| candle.is_final);
        let point = last.and_then(|day| self.company.points.get(day));
        for mark in self.marks_of(candle) {
            line.push_span(Text::styled(format!("{} ", mark.letter), mark_style(mark)).bold());
            line.push_span(format!("{}  ", mark.text));
        }
        for (which, style) in shown(charts.averages) {
            line.push_span(Text::styled("━ ", style));
            let value = point.and_then(|point| point.averages[which]);
            let value = value.map_or("none yet".to_owned(), |value| price(value, market));
            let days = AVERAGES[which];
            line.push_span(Text::styled(format!("{days}-day average "), theme::quiet()));
            line.push_span(format!("{value}  "));
        }
        let Some(point) = point else {
            return line;
        };
        if let Some(strength) = point.strength.filter(|_| self.rows[4].height > 0) {
            line.push_span(Text::styled("RSI ", theme::quiet()));
            line.push_span(format!("{strength:.0}  "));
        }
        if self.rows[5].height > 0 {
            line.push_span(Text::styled("from the highest close ", theme::quiet()));
            line.push_span(format!("{:.1}%", point.fall));
        }
        line
    }

    /// The change between the closes of two candles.
    fn measured(&self, from: usize, to: usize) -> Line<'static> {
        let market = self.company.market();
        let (from, to) = (&self.candles[from], &self.candles[to]);
        let gap = to.close - from.close;
        let days = (to.last - from.last).get_days();
        let trading = to.days.end + usize::from(!to.is_final) - from.days.end;
        let dates = [from, to].map(|candle| candle.last.strftime("%d %b %Y").to_string());
        let style = of_change(gap);
        let mut line = Line::from(format!("{} → {}  ", dates[0], dates[1]).bold());
        let mark = if gap.is_sign_negative() { "-" } else { "+" };
        let amount = price(gap.abs(), market);
        let amount = format!("{mark}{}{amount}  ", sign(market.currency()));
        line.push_span(Text::styled(amount, style).bold());
        if let Some(change) = percent_change(from.close, to.close) {
            line.push_span(Text::styled(format!("{}  ", signed(change)), style).bold());
        }
        let s = if trading == 1 { "" } else { "s" };
        let text = format!("{trading} trading day{s}, {days} by the calendar");
        line.push_span(Text::styled(text, theme::quiet()));
        line
    }

    /// The marks between the candle before and this one. Results can be filed
    /// on a Sunday.
    fn marks_of(&self, candle: &Candle) -> impl Iterator<Item = &Mark> {
        let place = candle.days.start.checked_sub(1);
        let before = place.and_then(|place| self.company.bars.get(place));
        let before = before.map(|bar| bar.day);
        let last = candle.last;
        self.marks
            .iter()
            .filter(move |mark| mark.day <= last && before.is_some_and(|before| before < mark.day))
    }

    fn value(&self, buffer: &mut Buffer, y: u16, text: &str, style: Style) {
        let plot = self.rows[2];
        let width = usize::from(self.inner.right().saturating_sub(plot.right()));
        buffer.set_stringn(plot.right() + 1, y, text, width.saturating_sub(1), style);
    }

    fn draw_grid(&self, buffer: &mut Buffer, area: Rect) {
        let market = self.company.market();
        let values = self.scale.round_values(usize::from(area.height / 2).max(2));
        let digits = places(&values);
        for value in values {
            let Some(line) = self.scale.line(value, area.height) else {
                continue;
            };
            for x in (area.x..area.right()).step_by(2) {
                buffer.set_string(x, area.y + line, "·", theme::lines());
            }
            let value = Decimal::try_from(value).unwrap_or_default();
            let text = market.digits().group(value, digits);
            self.value(buffer, area.y + line, &text, theme::quiet());
        }
        // The exact last price stands out between the round values.
        if let Some(last) = self.candles.last() {
            let before = self.candles.iter().rev().nth(1);
            let change = before.map_or(Decimal::ZERO, |before| last.close - before.close);
            self.draw_value(buffer, area, last.close, of_change(change).reversed());
        }
    }

    fn draw_value(&self, buffer: &mut Buffer, area: Rect, value: Decimal, style: Style) {
        let place = value.to_f64().unwrap_or(0.0);
        if let Some(line) = self.scale.line(place, area.height) {
            let text = price(value, self.company.market());
            self.value(buffer, area.y + line, &text, style);
        }
    }

    fn draw_averages(&self, buffer: &mut Buffer, area: Rect, averages: Averages) {
        let columns = self.columns();
        for (which, style) in shown(averages) {
            let points = self.points().iter().zip(&columns);
            let values = points.filter_map(|(point, column)| {
                let value = point.averages[which]?.to_f64()?;
                Some((*column, self.scale.place(value)))
            });
            draw_dots(buffer, area, values, style);
        }
    }

    fn draw_line(&self, buffer: &mut Buffer, area: Rect) {
        let slot = f64::from(area.width) / self.candles.len().max(1) as f64;
        let candles = self.candles.iter().enumerate();
        let values = candles.map(|(place, candle)| {
            let close = candle.close.to_f64().unwrap_or(0.0);
            ((place as f64 + 0.5) * slot, self.scale.place(close))
        });
        draw_dots(buffer, area, values, theme::blue());
    }

    /// Every candle in halves of a line: the thin part from the lowest to the
    /// highest price, and the thick part from the opening to the close.
    fn draw_candles(&self, buffer: &mut Buffer, area: Rect) {
        let halves = f64::from(area.height * 2);
        let place = |value: Decimal| {
            let place = self.scale.place(value.to_f64().unwrap_or(0.0));
            ((1.0 - place) * halves).floor().clamp(0.0, halves - 1.0) as u16
        };
        for (candle, middle) in self.candles.iter().zip(&self.middles) {
            let style = match candle.is_final {
                true => of_change(candle.close - candle.open),
                false => theme::quiet(),
            };
            let wick = place(candle.high)..=place(candle.low);
            let body = place(candle.open.max(candle.close))..=place(candle.open.min(candle.close));
            let part = |half: u16| match half {
                half if body.contains(&half) => Part::Body,
                half if wick.contains(&half) => Part::Wick,
                _ => Part::Nothing,
            };
            for line in wick.start() / 2..=wick.end() / 2 {
                let parts = (part(line * 2), part(line * 2 + 1));
                let y = area.y + line;
                let is_wide = self.body > 1 && (parts.0 == Part::Body || parts.1 == Part::Body);
                if is_wide {
                    let half = self.body / 2;
                    let first = middle.saturating_sub(half);
                    let last = (middle + half).min(area.width - 1);
                    for column in first..=last {
                        buffer.set_string(area.x + column, y, wide(parts), style);
                    }
                } else {
                    buffer.set_string(area.x + middle, y, thin(parts), style);
                }
            }
        }
    }

    fn draw_volume(&self, buffer: &mut Buffer, area: Rect) {
        if area.height == 0 {
            return;
        }
        let largest = self.candles.iter().map(|candle| candle.volume).max();
        let largest = largest.unwrap_or(0).max(1);
        let market = self.company.market();
        self.value(buffer, area.y, &short(largest, market), theme::quiet());
        self.value(buffer, area.bottom() - 1, "Volume", theme::quiet());
        // With several days in one column the largest one is seen.
        let mut order: Vec<usize> = (0..self.candles.len()).collect();
        order.sort_by_key(|place| self.candles[*place].volume);
        for place in order {
            let (candle, middle) = (&self.candles[place], self.middles[place]);
            let eighths = f64::from(area.height) * 8.0;
            let height = candle.volume as f64 / largest as f64 * eighths;
            let height = height.ceil() as u16;
            let style = theme::faint(tone_of(candle.close - candle.open));
            let half = self.body / 2;
            let columns = middle.saturating_sub(half)..=(middle + half).min(area.width - 1);
            for line in 0..area.height {
                let part = height.saturating_sub(line * 8).min(8);
                if part > 0 {
                    let bar = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][usize::from(part) - 1];
                    for column in columns.clone() {
                        let y = area.bottom() - 1 - line;
                        buffer.set_string(area.x + column, y, bar, style);
                    }
                }
            }
        }
    }

    fn draw_strength(&self, buffer: &mut Buffer, area: Rect) {
        if area.height == 0 {
            return;
        }
        let scale = Scale::exactly(0.0, 100.0);
        // Above 70 and below 30 the price moved far in a short time.
        for value in [70.0, 30.0] {
            if let Some(line) = scale.line(value, area.height) {
                for x in (area.x..area.right()).step_by(2) {
                    buffer.set_string(x, area.y + line, "·", theme::lines());
                }
                let text = format!("{value:.0}");
                self.value(buffer, area.y + line, &text, theme::quiet());
            }
        }
        let name = format!("RSI {STRENGTH_DAYS}");
        self.value(buffer, area.bottom() - 1, &name, theme::quiet());
        let columns = self.columns();
        let points = self.points().iter().zip(&columns);
        let values =
            points.filter_map(|(point, column)| Some((*column, scale.place(point.strength?))));
        draw_dots(buffer, area, values, theme::violet());
    }

    fn draw_fall(&self, buffer: &mut Buffer, area: Rect) {
        if area.height == 0 {
            return;
        }
        let worst = self.points().iter().map(|point| point.fall);
        let worst = worst.fold(0.0, f64::min);
        let scale = Scale::exactly(worst.min(-1.0) * 1.05, 0.0);
        self.value(buffer, area.y, "Fall", theme::quiet());
        let text = format!("{worst:.1}%");
        self.value(buffer, area.bottom() - 1, &text, Tone::Bad.style());
        let columns = self.columns();
        let points = self.points().iter().zip(&columns);
        let values = points.map(|(point, column)| (*column, scale.place(point.fall)));
        draw_dots(buffer, area, values, Tone::Bad.style());
    }

    /// The dates below, and the marks where something happened.
    fn draw_dates(&self, buffer: &mut Buffer, area: Rect) {
        for (column, text) in dates(&self.candles, &self.middles, area.width) {
            buffer.set_string(area.x + column, area.y, text, theme::quiet());
        }
        for (candle, middle) in self.candles.iter().zip(&self.middles) {
            if let Some(mark) = self.marks_of(candle).last() {
                let y = self.rows[2].bottom().saturating_sub(1);
                let style = mark_style(mark).bold();
                buffer.set_string(area.x + middle, y, mark.letter, style);
            }
        }
    }

    fn draw_cross_hair(&self, buffer: &mut Buffer, plot: Rect, whole: Rect) {
        let Some(cursor) = self.cursor else {
            return;
        };
        let column = plot.x + self.middles[cursor];
        if let Some(anchor) = self.anchor {
            let other = plot.x + self.middles[anchor];
            let (first, last) = (column.min(other), column.max(other));
            for y in whole.top()..whole.bottom() {
                for x in first..=last {
                    let cell = &mut buffer[(x, y)];
                    cell.set_style(theme::picked());
                }
            }
        }
        let close = self.candles[cursor].close;
        let line = self.scale.line(close.to_f64().unwrap_or(0.0), plot.height);
        let is_free = |text: &str| text == " " || text == "·";
        if let Some(line) = line {
            for x in plot.left()..plot.right() {
                let cell = &mut buffer[(x, plot.y + line)];
                if is_free(cell.symbol()) {
                    cell.set_symbol("─").set_style(theme::quiet());
                }
            }
        }
        for y in whole.top()..whole.bottom() {
            let cell = &mut buffer[(column, y)];
            if is_free(cell.symbol()) || cell.symbol() == "─" {
                let is_cross = cell.symbol() == "─";
                let symbol = if is_cross { "┼" } else { "│" };
                cell.set_symbol(symbol).set_style(theme::page());
            }
            cell.set_style(theme::picked());
        }
        self.draw_value(buffer, plot, close, theme::badge());
    }
}

/// How the lines of the panel are shared out.
fn rows(charts: &Charts, inner: Rect, columns: u16) -> [Rect; 7] {
    let is_measuring = charts.anchor.is_some() && charts.anchor != charts.cursor;
    let texts = if inner.height >= 16 { 2 } else { 1 } + u16::from(is_measuring);
    let rest = inner.height.saturating_sub(texts + 2);
    let volume = if rest >= 6 { (rest / 6).clamp(2, 6) } else { 0 };
    let mut left = rest - volume;
    // The price keeps so many lines, whatever is switched on. It gives up more
    // of them for the part that was asked for.
    let mut take = |is_on: bool, least: u16| {
        let height = (rest / 5).clamp(3, 8);
        let height = if is_on && left >= least + height {
            height
        } else {
            0
        };
        left -= height;
        height
    };
    let (strength, fall) = if charts.is_fall_first {
        let fall = take(charts.has_fall, 4);
        (take(charts.has_strength, 10), fall)
    } else {
        (take(charts.has_strength, 4), take(charts.has_fall, 10))
    };
    let heights = [1, texts, left, volume, strength, fall, 1];
    let rows = Layout::vertical(heights.map(Constraint::Length)).areas(inner);
    let mut place = 0;
    rows.map(|row: Rect| {
        place += 1;
        // The tools and the texts may go up to the edge.
        let width = if place <= 2 { row.width } else { columns };
        Rect { width, ..row }
    })
}

/// How many columns the values beside the chart need, with an empty one.
fn value_width(company: &Company, bars: &[DailyBar]) -> u16 {
    let market = company.market();
    let highest = bars.iter().map(|bar| bar.high).max().unwrap_or_default();
    let width = price(highest, market).chars().count().max("Volume".len());
    u16::try_from(width).unwrap_or(10) + 1
}

/// On the day of a split the price of today is not on the scale of the others.
fn is_on_one_scale(company: &Company, today: &DailyBar) -> bool {
    company.bars.last().is_none_or(|last| {
        let (_, jump) = since_last_jump(&[last.clone(), today.clone()], company.market());
        jump.is_none()
    })
}

/// The averages that are drawn, each with its colour.
fn shown(averages: Averages) -> impl Iterator<Item = (usize, Style)> {
    let first = match averages {
        Averages::All => 0,
        Averages::Longest => 2,
        Averages::None => AVERAGES.len(),
    };
    let styles = [theme::violet(), theme::teal(), theme::gold()];
    styles.into_iter().enumerate().skip(first)
}

fn draw_dots(
    buffer: &mut Buffer,
    area: Rect,
    points: impl Iterator<Item = (f64, f64)>,
    style: Style,
) {
    let mut dots = Dots::new(area);
    dots.join(points);
    dots.draw(buffer, area, style);
}

fn tone_of(change: Decimal) -> Tone {
    match change {
        change if change > Decimal::ZERO => Tone::Good,
        change if change < Decimal::ZERO => Tone::Bad,
        _ => Tone::Neutral,
    }
}

fn of_change(change: Decimal) -> Style {
    tone_of(change).style()
}

fn mark_style(mark: &Mark) -> Style {
    match mark.letter {
        "S" => theme::gold(),
        _ => theme::blue(),
    }
}

/// What half a line of a candle is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Nothing,
    Wick,
    Body,
}

fn thin(halves: (Part, Part)) -> &'static str {
    use Part::*;
    match halves {
        (Nothing, Nothing) => " ",
        (Nothing, Wick) => "╷",
        (Nothing, Body) => "╻",
        (Wick, Nothing) => "╵",
        (Wick, Wick) => "│",
        (Wick, Body) => "╽",
        (Body, Nothing) => "╹",
        (Body, Wick) => "╿",
        (Body, Body) => "┃",
    }
}

fn wide(halves: (Part, Part)) -> &'static str {
    match halves {
        (Part::Body, Part::Body) => "█",
        (Part::Body, _) => "▀",
        _ => "▄",
    }
}

/// A large number in few letters: "1.2 Cr" or "3.4M".
fn short(value: u64, market: stockstar_core::Market) -> String {
    let steps: [(u64, &str); 3] = match market {
        stockstar_core::Market::India => [(10_000_000, " Cr"), (100_000, " L"), (1_000, "K")],
        stockstar_core::Market::UnitedStates => {
            [(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")]
        }
    };
    let step = steps.into_iter().find(|(size, _)| value >= *size);
    step.map_or_else(
        || value.to_string(),
        |(size, name)| format!("{:.1}{name}", value as f64 / size as f64),
    )
}

/// The dates below a chart: days, months or years, as there is room.
fn dates(candles: &[Candle], middles: &[u16], width: u16) -> Vec<(u16, String)> {
    let (Some(first), Some(last)) = (candles.first(), candles.last()) else {
        return Vec::new();
    };
    let days = (last.last - first.first).get_days();
    // The more important ones take their places first.
    let mut wanted: Vec<(u8, u16, String)> = Vec::new();
    for (place, (candle, column)) in candles.iter().zip(middles).enumerate() {
        let before = place.checked_sub(1).map(|place| candles[place].last);
        let is_new = |part: fn(Date) -> i16| before.is_some_and(|b| part(b) != part(candle.last));
        let new_year = is_new(|day| day.year());
        let new_month = is_new(|day| i16::from(day.month()));
        let name = |format: &str| candle.last.strftime(format).to_string();
        let label = match days {
            ..=45 => (u8::from(before.is_some()), name("%d %b")),
            _ if new_year => (0, name("%Y")),
            _ if before.is_none() => (1, name("%b %Y")),
            ..=1200 if new_month => (2, name("%b")),
            _ => continue,
        };
        wanted.push((label.0, *column, label.1));
    }
    wanted.sort_by_key(|(rank, column, _)| (*rank, *column));
    let mut taken: Vec<(u16, String)> = Vec::new();
    for (_, column, text) in wanted {
        let length = |text: &str| u16::try_from(text.chars().count()).unwrap_or(0);
        let end = column + length(&text);
        let is_free = taken
            .iter()
            .all(|(other, text)| end + 2 <= *other || other + length(text) + 2 <= column);
        if end <= width && is_free {
            taken.push((column, text));
        }
    }
    taken
}
