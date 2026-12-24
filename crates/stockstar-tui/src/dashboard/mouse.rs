//! What the mouse points at.
//!
//! Each time the screen is drawn, it notes which parts of it can be clicked. A
//! click looks up the part under it, so it always fits what the user sees.

use std::{
    io::stdout,
    ops::Range,
    panic,
    time::{Duration, Instant},
};

use ratatui::{
    crossterm::{
        event::{DisableMouseCapture, EnableMouseCapture, KeyCode},
        execute,
    },
    layout::{Position, Rect},
};

use super::{Screen, charts};

/// Two clicks on the same row within this time open it.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// Something that can be clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    /// The name of a screen in the top line.
    Screen(Screen),
    /// A key that the bottom line names.
    Key(KeyCode),
    /// The field of the search.
    Search,
    /// The field with the folder of the results files.
    Folder,
    /// A row of the list on this screen.
    Row(usize),
    /// The field for the key of a service.
    Field(usize),
    /// The address where that key is to be had.
    Page(usize),
    /// The chart of the price.
    Chart,
    /// The name of a range above it.
    Range(charts::Range),
    /// Covers what is behind it.
    Cover,
}

/// The parts of the screen that can be clicked. A later one lies on top.
#[derive(Default)]
pub struct Spots(Vec<(Rect, Spot)>);

impl Spots {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn add(&mut self, area: Rect, spot: Spot) {
        self.0.push((area, spot));
    }

    /// The rows of a table that are on the screen. `area` is the table without
    /// its header, `step` the lines from one row to the next, and `offset` the
    /// first row that is shown. The rows are counted from `first`.
    pub fn add_rows(&mut self, area: Rect, step: u16, offset: usize, count: usize, first: usize) {
        let tops = (area.top()..area.bottom()).step_by(usize::from(step.max(1)));
        for (y, row) in tops.zip(offset..count) {
            let height = step.min(area.bottom() - y);
            self.add(Rect { y, height, ..area }, Spot::Row(first + row));
        }
    }

    /// A key that the bottom line in `area` names at these columns. Where it
    /// names two, as in "↑↓ move", the first letter is the one and the rest is
    /// the other.
    pub fn add_keys(&mut self, columns: Range<u16>, area: Rect, name: &str) {
        let place = Rect {
            x: area.x + columns.start,
            width: columns.end - columns.start,
            ..area
        };
        for (index, key) in (0..).zip(keys_of(name)) {
            let x = place.x + index;
            let width = place.width.saturating_sub(index);
            let rest = Rect { x, width, ..place };
            self.add(rest.intersection(area), Spot::Key(key));
        }
    }

    pub fn at(&self, column: u16, row: u16) -> Option<(Rect, Spot)> {
        let point = Position::new(column, row);
        let mut spots = self.0.iter().rev();
        spots.find(|(area, _)| area.contains(point)).copied()
    }
}

/// The keys that a name in the bottom line stands for.
fn keys_of(name: &str) -> Vec<KeyCode> {
    match name {
        "Enter" => vec![KeyCode::Enter],
        "Esc" => vec![KeyCode::Esc],
        "Tab" => vec![KeyCode::Tab],
        "Del" => vec![KeyCode::Delete],
        letters => letters.chars().map(key_of).collect(),
    }
}

fn key_of(letter: char) -> KeyCode {
    match letter {
        '↑' => KeyCode::Up,
        '↓' => KeyCode::Down,
        '←' => KeyCode::Left,
        '→' => KeyCode::Right,
        letter => KeyCode::Char(letter),
    }
}

/// The inside of a table without the lines of its header.
pub fn below_header(inner: Rect, header: u16) -> Rect {
    let header = header.min(inner.height);
    Rect {
        y: inner.y + header,
        height: inner.height - header,
        ..inner
    }
}

/// Tells a double click from two single ones.
#[derive(Default)]
pub struct Clicks(Option<(Screen, usize, Instant)>);

impl Clicks {
    /// Notes a click on a row, and tells whether it is the second one.
    pub fn is_double(&mut self, screen: Screen, row: usize) -> bool {
        let is_double = self.0.take().is_some_and(|(before, same, at)| {
            (before, same) == (screen, row) && at.elapsed() < DOUBLE_CLICK
        });
        if !is_double {
            self.0 = Some((screen, row, Instant::now()));
        }
        is_double
    }
}

/// While this lives, the terminal sends clicks to the dashboard and does not
/// use them itself, for example to mark text.
pub struct Capture(());

impl Capture {
    /// Call it after the terminal is set up. In a terminal without a mouse
    /// nothing happens.
    pub fn start() -> Self {
        // After a crash the shell must not get the clicks as strange letters.
        let next = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            release();
            next(info);
        }));
        let _ = execute!(stdout(), EnableMouseCapture);
        Self(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        release();
    }
}

fn release() {
    let _ = execute!(stdout(), DisableMouseCapture);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_finds_what_lies_on_top() {
        let mut spots = Spots::default();
        let area = Rect::new(2, 10, 20, 5);
        // Every second line is empty and belongs to the row above it.
        spots.add_rows(area, 2, 3, 9, 100);
        assert_eq!(spots.at(2, 9), None);
        assert_eq!(spots.at(22, 10), None);
        let row = |y| spots.at(5, y).map(|(_, spot)| spot);
        assert_eq!(row(10), Some(Spot::Row(103)));
        assert_eq!(row(11), Some(Spot::Row(103)));
        assert_eq!(row(12), Some(Spot::Row(104)));
        assert_eq!(row(14), Some(Spot::Row(105)));
        assert_eq!(row(15), None);
        spots.add(area, Spot::Cover);
        assert_eq!(spots.at(5, 10), Some((area, Spot::Cover)));
    }

    #[test]
    fn there_are_no_rows_below_the_last_one() {
        let mut spots = Spots::default();
        spots.add_rows(Rect::new(0, 0, 9, 9), 1, 0, 2, 0);
        assert!(spots.at(0, 1).is_some() && spots.at(0, 2).is_none());
    }

    #[test]
    fn only_the_same_row_is_clicked_twice() {
        let mut clicks = Clicks::default();
        assert!(!clicks.is_double(Screen::Watchlist, 1));
        assert!(!clicks.is_double(Screen::Watchlist, 2));
        assert!(clicks.is_double(Screen::Watchlist, 2));
        // A third click starts anew.
        assert!(!clicks.is_double(Screen::Watchlist, 2));
        assert!(!clicks.is_double(Screen::Import, 2));
    }
}
