use std::{fmt, str::FromStr};

use chrono::{Days, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The time a figure covers. Balance sheet figures are at one date; income
/// and cash flow figures run from a first day to a last day, both included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Period {
    Instant(NaiveDate),
    Duration { start: NaiveDate, end: NaiveDate },
}

/// How long a duration is, counted in whole calendar months.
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
    Reversed { start: NaiveDate, end: NaiveDate },
}

impl Period {
    pub fn duration(start: NaiveDate, end: NaiveDate) -> Result<Self, PeriodError> {
        if end < start {
            return Err(PeriodError::Reversed { start, end });
        }
        Ok(Self::Duration { start, end })
    }

    pub fn start(&self) -> Option<NaiveDate> {
        match *self {
            Self::Instant(_) => None,
            Self::Duration { start, .. } => Some(start),
        }
    }

    pub fn end(&self) -> NaiveDate {
        match *self {
            Self::Instant(end) | Self::Duration { end, .. } => end,
        }
    }

    /// `None` for a balance sheet date.
    pub fn length(&self) -> Option<PeriodLength> {
        let Self::Duration { start, end } = *self else {
            return None;
        };
        let after_end = end.checked_add_days(Days::new(1));
        let is = |months| {
            after_end.is_some() && start.checked_add_months(Months::new(months)) == after_end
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
            PeriodLength::Other
        })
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
        let date = |s: &str| {
            NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").map_err(|_| PeriodError::Format)
        };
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
        ];
        for (raw, expected) in cases {
            assert_eq!(period(raw).length(), Some(expected), "{raw}");
        }
        assert_eq!(period("2025-03-31").length(), None);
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
        let period = Period::duration(NaiveDate::MIN, NaiveDate::MAX).unwrap();
        assert_eq!(period.length(), Some(PeriodLength::Other));
    }
}
