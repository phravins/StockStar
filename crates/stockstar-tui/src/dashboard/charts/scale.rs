//! Where a price stands between the bottom and the top of a chart, and the dots
//! that lines are made of.

use ratatui::{buffer::Buffer, layout::Rect, style::Style};

/// The values from the bottom to the top.
#[derive(Debug, Clone, Copy)]
pub struct Scale {
    low: f64,
    high: f64,
    /// The same way up is the same percentage, not the same amount.
    in_percent: bool,
}

impl Scale {
    /// Holds these two values with a little room around them.
    pub fn around(lowest: f64, highest: f64, in_percent: bool) -> Self {
        let in_percent = in_percent && lowest > 0.0;
        let least = highest.abs().max(0.01) * 0.01;
        if in_percent {
            let room = ((highest / lowest).ln() * 0.03).max(0.005).exp();
            return Self {
                low: lowest / room,
                high: highest * room,
                in_percent,
            };
        }
        let room = ((highest - lowest) * 0.03).max(least / 2.0);
        Self {
            low: lowest - room,
            high: highest + room,
            in_percent,
        }
    }

    pub const fn exactly(low: f64, high: f64) -> Self {
        Self {
            low,
            high,
            in_percent: false,
        }
    }

    /// 0 for the bottom and 1 for the top.
    pub fn place(&self, value: f64) -> f64 {
        if self.in_percent {
            let value = value.max(f64::MIN_POSITIVE);
            (value / self.low).ln() / (self.high / self.low).ln()
        } else {
            (value - self.low) / (self.high - self.low)
        }
    }

    /// The line of an area with so many lines, counted from its top, or `None`
    /// outside of it.
    pub fn line(&self, value: f64, lines: u16) -> Option<u16> {
        let place = self.place(value);
        let line = ((1.0 - place) * f64::from(lines)).floor();
        (0.0..f64::from(lines))
            .contains(&line)
            .then_some(line as u16)
    }

    /// Round values within the scale, no more than so many.
    pub fn round_values(&self, most: usize) -> Vec<f64> {
        let most = most.max(1);
        if self.in_percent && self.high / self.low > 4.0 {
            for leading in [
                &[1.0, 1.5, 2.0, 3.0, 5.0, 7.0][..],
                &[1.0, 2.0, 5.0],
                &[1.0],
            ] {
                let values = self.powers(leading);
                if (2..=most).contains(&values.len()) {
                    return values;
                }
            }
        }
        let span = self.high - self.low;
        let mut power = 10_f64.powf((span / most as f64).log10().floor());
        loop {
            for leading in [1.0, 2.0, 2.5, 5.0] {
                let step = leading * power;
                let (first, last) = ((self.low / step).ceil(), (self.high / step).floor());
                if last - first < most as f64 {
                    let count = (last - first).max(-1.0) as i32 + 1;
                    return (0..count).map(|n| (first + f64::from(n)) * step).collect();
                }
            }
            power *= 10.0;
        }
    }

    /// These numbers times every power of ten, as far as they are in the scale.
    fn powers(&self, leading: &[f64]) -> Vec<f64> {
        let (first, last) = (self.low.log10().floor(), self.high.log10().floor());
        let powers = (first as i32..=last as i32).map(|power| 10_f64.powi(power));
        let values = powers.flat_map(|power| leading.iter().map(move |value| value * power));
        let inside = self.low..=self.high;
        values.filter(|value| inside.contains(value)).collect()
    }
}

/// How many decimals these round values need. Money has two or none.
pub fn places(values: &[f64]) -> u32 {
    let fits = |places: &u32| {
        let size = 10_f64.powi(*places as i32);
        let is_whole = |value: &f64| (value * size - (value * size).round()).abs() < 1e-6;
        values.iter().all(is_whole)
    };
    match (0..4).find(fits) {
        Some(0) => 0,
        Some(1 | 2) => 2,
        Some(places) => places,
        None => 4,
    }
}

/// Dots for lines: two beside and four above each other in every letter.
pub struct Dots {
    width: usize,
    height: usize,
    letters: Vec<u8>,
}

impl Dots {
    pub fn new(area: Rect) -> Self {
        let (width, height) = (usize::from(area.width), usize::from(area.height));
        Self {
            width,
            height,
            letters: vec![0; width * height],
        }
    }

    fn set(&mut self, x: i64, y: i64) {
        const BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return;
        };
        let (column, line) = (x / 2, y / 4);
        if column < self.width && line < self.height {
            self.letters[line * self.width + column] |= BITS[x % 2][y % 4];
        }
    }

    /// Joins points by straight lines. Each has its column, which can be
    /// between two, and its place from the bottom to the top.
    pub fn join(&mut self, points: impl Iterator<Item = (f64, f64)>) {
        let most = (self.height * 4) as f64;
        let mut before: Option<(i64, i64)> = None;
        for (column, place) in points {
            // A value far outside would take forever to draw.
            let place = place.clamp(-1.0, 2.0);
            let end = (
                (column * 2.0).floor() as i64,
                ((1.0 - place) * most).floor().min(most * 2.0) as i64,
            );
            // The highest place is within the first line of dots.
            let end = (end.0, if place == 0.0 { end.1 - 1 } else { end.1 });
            let start = before.unwrap_or(end);
            let (wide, high) = (end.0 - start.0, end.1 - start.1);
            let steps = wide.abs().max(high.abs()).max(1);
            for step in 0..=steps {
                let part =
                    |length: i64| (length as f64 * step as f64 / steps as f64).round() as i64;
                self.set(start.0 + part(wide), start.1 + part(high));
            }
            before = Some(end);
        }
    }

    /// Draws the dots over what is there. Letters without a dot stay.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect, style: Style) {
        let places = area.rows().flat_map(|row| row.columns());
        for (place, bits) in places.zip(&self.letters) {
            if *bits != 0
                && let Some(letter) = char::from_u32(0x2800 + u32::from(*bits))
            {
                let cell = &mut buffer[(place.x, place.y)];
                cell.set_char(letter).set_style(style);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_have_their_place() {
        let even = Scale::exactly(100.0, 300.0);
        assert_eq!(
            [100.0, 200.0, 300.0].map(|v| even.place(v)),
            [0.0, 0.5, 1.0]
        );
        assert_eq!(even.line(299.0, 10), Some(0));
        assert_eq!(even.line(101.0, 10), Some(9));
        assert_eq!(even.line(301.0, 10), None);
        assert_eq!(even.line(99.0, 10), None);
        // Twice as much is always the same way up.
        let percent = Scale::around(100.0, 400.0, true);
        let up = |from: f64, to: f64| percent.place(to) - percent.place(from);
        assert!((up(100.0, 200.0) - up(200.0, 400.0)).abs() < 1e-9);
        assert!(percent.place(100.0) > 0.0 && percent.place(400.0) < 1.0);
    }

    #[test]
    fn the_values_beside_a_chart_are_round_and_few() {
        let values =
            |low, high, percent, most| Scale::around(low, high, percent).round_values(most);
        assert_eq!(
            values(612.0, 1071.0, false, 5),
            [600.0, 700.0, 800.0, 900.0, 1000.0]
        );
        assert_eq!(values(142.0, 237.0, false, 4), [150.0, 175.0, 200.0, 225.0]);
        assert_eq!(values(10.0, 1000.0, true, 5), [10.0, 100.0, 1000.0]);
        assert_eq!(
            values(10.0, 1000.0, true, 7),
            [10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0]
        );
        // A price that never moves, one that costs nearly nothing, and a huge
        // one.
        for (low, high) in [(100.0, 100.0), (0.0001, 0.0002), (9.99, 1e9), (0.0, 0.0)] {
            for percent in [false, true] {
                for most in 1..12 {
                    let scale = Scale::around(low, high, percent);
                    let values = scale.round_values(most);
                    assert!(values.len() <= most, "{values:?}");
                    let inside = |value: &f64| (-0.001..=1.001).contains(&scale.place(*value));
                    assert!(values.iter().all(inside), "{low} {high} {values:?}");
                }
            }
        }
        assert_eq!(places(&[100.0, 200.0]), 0);
        assert_eq!(places(&[2.5, 5.0]), 2);
        assert_eq!(places(&[0.25, 0.5]), 2);
        assert_eq!(places(&[0.002, 0.004]), 3);
    }

    #[test]
    fn a_line_is_made_of_dots_without_gaps() {
        let area = Rect::new(0, 0, 4, 2);
        let mut dots = Dots::new(area);
        dots.join([(0.0, 0.0), (3.5, 1.0)].into_iter());
        let mut buffer = Buffer::empty(area);
        dots.draw(&mut buffer, area, Style::new());
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert_eq!(text, "  ⡠⠊⡠⠊  ");
        // Values far outside end quickly and draw nothing wrong.
        dots.join([(0.0, -1e300), (3.5, 1e300)].into_iter());
    }
}
