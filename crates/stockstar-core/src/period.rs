use std::{fmt, str::FromStr};

use jiff::{ToSpan, civil::Date};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::parse_date;

/// The time a figure covers. Balance sheet figures are at one date; income
/// and cash flow figures run from a first day to a last day, both included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Period {
    Instant(Date),
    Duration { start: Date, end: Date },
}

/// How long a duration is, counted in whole calendar months. Many companies
/// outside India close their books on the same weekday every year, so whole
/// weeks count too: a year then has 52 or 53 of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodLength {
    Quarter,
    HalfYear,
    NineMonths,
    Year,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PeriodError {
    #[error("write a period as YYYY-MM-DD, or as YYYY-MM-DD..YYYY-MM-DD")]
    Format,
    #[error("the period ends on {end}, before it starts on {start}")]
    Reversed { start: Date, end: Date },
}

impl Period {
    pub fn duration(start: Date, end: Date) -> Result<Self, PeriodError> {
        if end < start {
            return Err(PeriodError::Reversed { start, end });
        }
        Ok(Self::Duration { start, end })
    }

    pub fn start(&self) -> Option<Date> {
        match *self {
            Self::Instant(_) => None,
            Self::Duration { start, .. } => Some(start),
        }
    }

    pub fn end(&self) -> Date {
        match *self {
            Self::Instant(end) | Self::Duration { end, .. } => end,
        }
    }

    /// `None` for a balance sheet date.
    pub fn length(&self) -> Option<PeriodLength> {
        let Self::Duration { start, end } = *self else {
            return None;
        };
        let after_end = end.tomorrow().ok();
        let is = |months: i32| {
            after_end.is_some() && start.checked_add(months.months()).ok() == after_end
        };
        Some(if is(3) {
            PeriodLength::Quarter
        } else if is(6) {
            PeriodLength::HalfYear
        } else if is(9) {
            PeriodLength::NineMonths
        } else if is(12) {
            PeriodLength::Year
        } else {
            by_weeks(start, end)
        })
    }
}

fn by_weeks(start: Date, end: Date) -> PeriodLength {
    let days = (end - start).get_days() + 1;
    match (days % 7, days / 7) {
        // Some companies have one longer quarter each year, of 16 or 17 weeks.
        (0, 12..=14 | 16 | 17) => PeriodLength::Quarter,
        (0, 24..=28) => PeriodLength::HalfYear,
        (0, 36..=40) => PeriodLength::NineMonths,
        (0, 52 | 53) => PeriodLength::Year,
        _ => PeriodLength::Other,
    }
}

impl Period {
    /// The period in words, for example "Year to 31 Mar 2025".
    pub fn title(&self) -> String {
        let end = self.end().strftime("%-d %b %Y");
        let length = match self.length() {
            None => return format!("At {end}"),
            Some(PeriodLength::Quarter) => "Quarter",
            Some(PeriodLength::HalfYear) => "Half year",
            Some(PeriodLength::NineMonths) => "Nine months",
            Some(PeriodLength::Year) => "Year",
            Some(PeriodLength::Other) => return format!("Period {self}"),
        };
        format!("{length} to {end}")
    }
}

impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Instant(date) => f.pad(&date.to_string()),
            Self::Duration { start, end } => f.pad(&format!("{start}..{end}")),
        }
    }
}

impl FromStr for Period {
    type Err = PeriodError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let date = |s: &str| parse_date(s.trim()).ok_or(PeriodError::Format);
        match raw.split_once("..") {
            Some((start, end)) => Self::duration(date(start)?, date(end)?),
            None => Ok(Self::Instant(date(raw)?)),
        }
    }
}

impl TryFrom<String> for Period {
    type Error = PeriodError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<Period> for String {
    fn from(value: Period) -> Self {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn period(raw: &str) -> Period {
        raw.parse().unwrap()
    }

    #[test]
    fn names_period_lengths() {
        let cases = [
            ("2025-04-01..2025-06-30", PeriodLength::Quarter),
            ("2025-01-01..2025-03-31", PeriodLength::Quarter),
            ("2025-04-01..2025-09-30", PeriodLength::HalfYear),
            ("2025-04-01..2025-12-31", PeriodLength::NineMonths),
            ("2023-04-01..2024-03-31", PeriodLength::Year),
            ("2023-03-01..2024-02-29", PeriodLength::Year),
            ("2025-04-02..2025-06-30", PeriodLength::Other),
            // Weeks, as Apple and Costco count them.
            ("2024-09-29..2025-09-27", PeriodLength::Year),
            ("2022-09-25..2023-09-30", PeriodLength::Year),
            ("2024-09-29..2024-12-28", PeriodLength::Quarter),
            ("2024-09-29..2025-03-29", PeriodLength::HalfYear),
            ("2024-09-29..2025-06-28", PeriodLength::NineMonths),
            ("2025-05-12..2025-08-31", PeriodLength::Quarter),
        ];
        for (raw, expected) in cases {
            assert_eq!(period(raw).length(), Some(expected), "{raw}");
        }
        assert_eq!(period("2025-03-31").length(), None);
    }

    #[test]
    fn titles_periods() {
        assert_eq!(
            period("2025-04-01..2025-06-30").title(),
            "Quarter to 30 Jun 2025"
        );
        assert_eq!(
            period("2024-04-01..2025-03-31").title(),
            "Year to 31 Mar 2025"
        );
        assert_eq!(period("2025-03-31").title(), "At 31 Mar 2025");
    }

    #[test]
    fn round_trips_as_text() {
        for raw in ["2025-03-31", "2025-04-01..2025-06-30"] {
            assert_eq!(period(raw).to_string(), raw);
        }
    }

    #[test]
    fn rejects_bad_periods() {
        assert_eq!("2025".parse::<Period>(), Err(PeriodError::Format));
        assert!(matches!(
            "2025-06-30..2025-04-01".parse::<Period>(),
            Err(PeriodError::Reversed { .. })
        ));
    }

    #[test]
    fn extreme_dates_do_not_panic() {
        let period = Period::duration(Date::MIN, Date::MAX).unwrap();
        assert_eq!(period.length(), Some(PeriodLength::Other));
    }
}
