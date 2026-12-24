//! Colours and the parts that all screens share.
//!
//! A terminal that says it can show every colour gets the exact ones, and the
//! others the closest of the 256 that nearly all of them know. With `NO_COLOR`
//! set there are none, and bold or reversed text takes their place.

use std::{ops::Range, sync::LazyLock};

use ratatui::{
    layout::Alignment,
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Cell, Padding},
};

static PLAIN: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()));

static EXACT: LazyLock<bool> = LazyLock::new(|| {
    let says = std::env::var("COLORTERM").unwrap_or_default();
    // Windows Terminal does not set the usual variable.
    says == "truecolor" || says == "24bit" || std::env::var_os("WT_SESSION").is_some()
});

fn colour(exact: u32, closest: u8) -> Color {
    if *PLAIN {
        Color::Reset
    } else if *EXACT {
        Color::from_u32(exact)
    } else {
        Color::Indexed(closest)
    }
}

const BACK: (u32, u8) = (0x0d_1117, 233);
const GOLD: (u32, u8) = (0xf0_be50, 221);

/// What a value or a message means for the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Middling,
    Bad,
    Neutral,
}

impl Tone {
    /// For points from 1 to 5.
    pub fn of_points(points: f64) -> Self {
        match points {
            p if p >= 3.5 => Self::Good,
            p if p >= 2.5 => Self::Middling,
            _ => Self::Bad,
        }
    }

    pub fn style(self) -> Style {
        match self {
            Self::Good => Style::new().fg(colour(0x56_c278, 78)),
            Self::Middling => gold(),
            Self::Bad => Style::new().fg(colour(0xf0_6e64, 203)),
            Self::Neutral => quiet(),
        }
    }
}

/// The whole screen, so that it looks the same in a light terminal.
pub fn page() -> Style {
    Style::new()
        .fg(colour(0xe1_e6ec, 254))
        .bg(colour(BACK.0, BACK.1))
}

pub fn quiet() -> Style {
    Style::new().fg(colour(0x8b_949e, 246))
}

pub fn lines() -> Style {
    Style::new().fg(colour(0x3a_4452, 240))
}

pub fn gold() -> Style {
    Style::new().fg(colour(GOLD.0, GOLD.1))
}

pub fn blue() -> Style {
    Style::new().fg(colour(0x64_aafa, 75))
}

/// Two more colours for lines in charts.
pub fn violet() -> Style {
    Style::new().fg(colour(0xbc_8cff, 141))
}

pub fn teal() -> Style {
    Style::new().fg(colour(0x39_c5cf, 44))
}

/// A darker shade, for what stands behind something else.
pub fn faint(tone: Tone) -> Style {
    let (exact, closest) = match tone {
        Tone::Good => (0x2f_6b44, 65),
        Tone::Bad => (0x8a_4541, 95),
        Tone::Middling | Tone::Neutral => (0x56_606c, 241),
    };
    Style::new().fg(colour(exact, closest))
}

pub fn badge() -> Style {
    let style = Style::new()
        .fg(colour(BACK.0, BACK.1))
        .bg(colour(GOLD.0, GOLD.1))
        .bold();
    if *PLAIN { style.reversed() } else { style }
}

/// The row that the keys act on.
pub fn picked() -> Style {
    if *PLAIN {
        Style::new().add_modifier(Modifier::REVERSED)
    } else {
        Style::new().bg(colour(0x1e_2a3c, 238))
    }
}

pub fn panel<'a>(title: impl Into<Line<'a>>) -> Block<'a> {
    let mut title: Line = title.into();
    title.spans.insert(0, " ".into());
    title.push_span(" ");
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(lines())
        .title(title.patch_style(page()))
        .padding(Padding::horizontal(1))
}

/// The title of a panel in bold.
pub fn heading<'a>(text: impl Into<String>) -> Line<'a> {
    Line::from(Span::from(text.into()).bold())
}

pub fn stars<'a>(count: u8) -> Vec<Span<'a>> {
    let filled = usize::from(count.min(5));
    vec![
        Span::styled("★".repeat(filled), gold()),
        Span::styled("☆".repeat(5 - filled), quiet()),
    ]
}

pub fn right<'a>(text: impl Into<Line<'a>>) -> Cell<'a> {
    Cell::from(text.into().alignment(Alignment::Right))
}

/// The columns of a line that belong to each key.
pub type Places<'a> = Vec<(Range<u16>, &'a str)>;

/// The keys at the bottom. When there is no room for all of them the last ones
/// go, but never the very last, which says how to leave. With the line come the
/// columns that each key and its words take up.
pub fn keys<'a>(keys: &[(&'a str, &'a str)], width: u16) -> (Line<'a>, Places<'a>) {
    let width = usize::from(width);
    let length = |keys: &[(&str, &str)], gap: usize| {
        let letters = keys.iter().map(|(key, what)| {
            let key = Span::from(*key).width();
            key + 1 + Span::from(*what).width() + gap
        });
        letters.sum::<usize>().saturating_sub(gap)
    };
    let mut keys = keys.to_vec();
    let gap = if length(&keys, 3) <= width { 3 } else { 2 };
    while keys.len() > 2 && length(&keys, gap) > width {
        keys.remove(keys.len() - 2);
    }
    let mut line = Line::default();
    let mut places = Vec::new();
    for (index, (key, what)) in keys.into_iter().enumerate() {
        if index > 0 {
            line.push_span(" ".repeat(gap));
        }
        let start = columns(&line);
        line.push_span(Span::styled(key, page()));
        line.push_span(Span::styled(format!(" {what}"), quiet()));
        places.push((start..columns(&line), key));
    }
    (line, places)
}

/// How many columns a line takes up.
pub fn columns(line: &Line) -> u16 {
    u16::try_from(line.width()).unwrap_or(u16::MAX)
}

/// Ends a line that is too long with "…", so that nobody takes it for complete.
pub fn fit(mut line: Line<'_>, width: u16) -> Line<'_> {
    let width = usize::from(width);
    if line.width() <= width {
        return line;
    }
    let mut room = width.saturating_sub(1);
    for span in &mut line.spans {
        let mut text = String::new();
        for letter in span.content.chars() {
            let size = Span::raw(letter.to_string()).width();
            if size > room {
                room = 0;
                break;
            }
            room -= size;
            text.push(letter);
        }
        span.content = text.into();
    }
    line.push_span("…");
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_to_leave_always_stays() {
        let all = [
            ("/", "search"),
            ("a", "add"),
            ("d", "remove"),
            ("q", "quit"),
        ];
        let text = |width| keys(&all, width).0.to_string();
        assert_eq!(text(80), "/ search   a add   d remove   q quit");
        assert_eq!(text(33), "/ search  a add  d remove  q quit");
        assert_eq!(text(25), "/ search  a add  q quit");
        assert_eq!(text(5), "/ search  q quit");
        // The mouse finds each key where it is shown.
        let places = keys(&all, 25).1;
        assert_eq!(places, [(0..8, "/"), (10..15, "a"), (17..23, "q")]);
    }

    #[test]
    fn a_long_line_ends_with_dots() {
        let line = || Line::from(vec!["₹ price ".into(), "of a share".into()]);
        assert_eq!(fit(line(), 18).to_string(), "₹ price of a share");
        assert_eq!(fit(line(), 12).to_string(), "₹ price of …");
        assert_eq!(fit(line(), 1).to_string(), "…");
    }
}
