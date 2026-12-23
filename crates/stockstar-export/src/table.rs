use jiff::civil::Date;
use rust_decimal::Decimal;
use stockstar_core::Digits;

/// One value of a table. Every kind of file writes it in its own way, so the
/// files cannot disagree.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Day(Date),
    Count(u64),
    /// Written with this many decimals. CSV files get the exact value.
    Number(Decimal, u32),
    /// 12.5 stands for 12.5%.
    Percent(Decimal),
    Times(Decimal),
}

impl Cell {
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text(value.into())
    }

    /// The cell as people read it.
    pub fn to_text(&self, digits: Digits) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Text(text) => text.clone(),
            Self::Day(day) => long_day(*day),
            Self::Count(count) => digits.group(Decimal::from(*count), 0),
            Self::Number(value, places) => digits.group(*value, *places),
            Self::Percent(value) => digits.group(*value, 2) + "%",
            Self::Times(value) => digits.group(*value, 2) + "x",
        }
    }
}

/// For example 5 Mar 2026.
pub fn long_day(day: Date) -> String {
    day.strftime("%-d %b %Y").to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    /// For numbers, so that their digits stand below each other.
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub title: String,
    pub align: Align,
    /// Whether long text continues on the next line.
    pub wraps: bool,
}

impl Column {
    pub fn left(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            align: Align::Left,
            wraps: false,
        }
    }

    pub fn right(title: impl Into<String>) -> Self {
        Self {
            align: Align::Right,
            ..Self::left(title)
        }
    }

    pub fn long(title: impl Into<String>) -> Self {
        Self {
            wraps: true,
            ..Self::left(title)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// Stands out, as a heading or a total does.
    pub strong: bool,
}

impl From<Vec<Cell>> for Row {
    fn from(cells: Vec<Cell>) -> Self {
        Self {
            cells,
            strong: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub title: &'static str,
    pub digits: Digits,
    /// What a reader has to know, for example the unit.
    pub note: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}
