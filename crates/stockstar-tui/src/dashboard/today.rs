//! The price of today so far, while the exchanges in India are open. It is not
//! final, so it is only shown: nothing stores it, and no star depends on it.

use std::time::Duration;

use jiff::{
    Timestamp,
    civil::{Date, Time, Weekday, time},
};
use stockstar_core::{DailyBar, ShareId, to_india_time};

/// The exchanges trade from the first to the second time.
const OPEN: Time = time(9, 15, 0, 0);
const CLOSE: Time = time(15, 30, 0, 0);
/// From then on the price of the day does not change any more.
const SETTLED: Time = time(15, 45, 0, 0);

pub const EVERY: Duration = Duration::from_secs(60);
/// How long to wait when there was no trading, as on a holiday.
const WHEN_CLOSED: Duration = Duration::from_secs(15 * 60);

/// What the exchange said last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Today {
    pub share: ShareId,
    /// There is none on a holiday.
    pub bar: Option<DailyBar>,
    pub at: Timestamp,
}

impl Today {
    /// The price, unless the finished day is stored by now.
    pub fn after(&self, share: &ShareId, last: Option<Date>) -> Option<(&DailyBar, Timestamp)> {
        let bar = self.bar.as_ref().filter(|_| self.share == *share)?;
        let is_new = last.is_none_or(|last| last < bar.day);
        is_new.then_some((bar, self.at))
    }
}

/// How long after the last answer the price is asked for again, or `None` when
/// there is nothing to ask for now.
pub fn wait(now: Timestamp, before: Option<&Today>) -> Option<Duration> {
    let now = to_india_time(now);
    let is_weekend = matches!(now.date().weekday(), Weekday::Saturday | Weekday::Sunday);
    if is_weekend || now.time() < OPEN {
        return None;
    }
    let Some(before) = before else {
        return Some(Duration::ZERO);
    };
    let asked = to_india_time(before.at);
    let is_settled = asked.date() == now.date() && asked.time() >= SETTLED;
    match before.bar {
        _ if is_settled => None,
        Some(_) => Some(EVERY),
        None => Some(WHEN_CLOSED),
    }
}

/// "at 14:32, not final", with the time in India.
pub fn as_of(at: Timestamp) -> String {
    let time = to_india_time(at).time().min(CLOSE);
    format!("at {}, not final", time.strftime("%H:%M"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_is_asked_for_only_while_it_can_change() {
        let at = |raw: &str| raw.parse::<Timestamp>().unwrap();
        let seen = |raw: &str, has_price: bool| Today {
            share: "INE0SYNTH010".parse().unwrap(),
            bar: has_price.then(|| DailyBar {
                day: to_india_time(at(raw)).date(),
                open: 1.into(),
                high: 1.into(),
                low: 1.into(),
                close: 1.into(),
                volume: 1,
            }),
            at: at(raw),
        };
        // 23 December 2026 is a Wednesday. India is five and a half hours ahead.
        assert_eq!(wait(at("2026-12-23T03:44:00Z"), None), None);
        assert_eq!(wait(at("2026-12-23T03:45:00Z"), None), Some(Duration::ZERO));
        assert_eq!(wait(at("2026-12-26T06:00:00Z"), None), None);
        let now = at("2026-12-23T06:00:00Z");
        let before = seen("2026-12-23T05:59:00Z", true);
        assert_eq!(wait(now, Some(&before)), Some(EVERY));
        let holiday = seen("2026-12-23T05:59:00Z", false);
        assert_eq!(wait(now, Some(&holiday)), Some(WHEN_CLOSED));
        // In the evening one answer is enough, but not one from before the end.
        let evening = at("2026-12-23T14:00:00Z");
        assert_eq!(wait(evening, Some(&before)), Some(EVERY));
        let last = seen("2026-12-23T10:15:00Z", true);
        assert_eq!(wait(evening, Some(&last)), None);
        assert_eq!(as_of(last.at), "at 15:30, not final");
        assert_eq!(as_of(before.at), "at 11:29, not final");

        let share = &last.share;
        let day = |raw: &str| Some(raw.parse().unwrap());
        assert!(last.after(share, day("2026-12-22")).is_some());
        assert!(last.after(share, day("2026-12-23")).is_none());
        assert!(last.after(&"INE0OTHER012".parse().unwrap(), None).is_none());
    }
}
