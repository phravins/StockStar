use std::ops::Range;

use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime},
    tz::Offset,
};

/// Reads a date written exactly as YYYY-MM-DD. Longer forms that hold a time
/// are refused, because dropping the time could move the date.
pub fn parse_date(raw: &str) -> Option<Date> {
    let shape = raw.len() == 10
        && raw.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    if !shape {
        return None;
    }
    let part = |at: Range<usize>| raw.get(at)?.parse().ok();
    let year = raw.get(..4)?.parse().ok()?;
    Date::new(year, part(5..7)?, part(8..10)?).ok()
}

/// India is 5 hours 30 minutes ahead of UTC all year.
const INDIA_AHEAD_MINUTES: i64 = 330;

/// The date and time on a clock in India.
pub fn to_india_time(at: Timestamp) -> DateTime {
    Offset::UTC
        .to_datetime(at)
        .saturating_add(INDIA_AHEAD_MINUTES.minutes())
}

/// The moment at which a clock in India shows the given date and time.
/// `None` only for dates at the far ends of the calendar.
pub fn from_india_time(at: DateTime) -> Option<Timestamp> {
    let utc = at.checked_sub(INDIA_AHEAD_MINUTES.minutes()).ok()?;
    Offset::UTC.to_timestamp(utc).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_have_one_form() {
        assert_eq!(parse_date("2024-02-29").unwrap().to_string(), "2024-02-29");
        for bad in [
            "2025-02-29",
            "2025-13-01",
            "2025-4-01",
            "25-04-01",
            "2025-04-01T00:00:00",
            "+025-04-01",
            "2025/04/01",
            " 2025-04-01",
            "2025-04-0é",
            "",
        ] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn india_time_is_half_an_hour_off() {
        let at: Timestamp = "2026-12-22T18:45:00Z".parse().unwrap();
        let local = to_india_time(at);
        assert_eq!(local.to_string(), "2026-12-23T00:15:00");
        assert_eq!(from_india_time(local), Some(at));
    }
}
