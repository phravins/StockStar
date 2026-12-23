//! Finds prices in one history that do not fit the rest of it. This also works
//! for shares that trade on one exchange only.
//!
//! A single jump proves nothing here, as a demerger can halve a price
//! overnight. A jump that is later taken back by the same factor does, and so
//! does a price from before a long pause that is many times too high or low.

use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::{
    DailyBar, HeldBar, Market,
    compare::{ABSURD, LONGEST_BREAK_DAYS, NOTABLE, divide, size},
};

/// From one day to the next no share goes this far by trading in India, where
/// exchanges stop it.
const JUMP: Decimal = Decimal::from_parts(19, 0, 0, false, 1);
/// In the United States shares of small companies do go further than that, and
/// come back.
const JUMP_WITHOUT_LIMITS: Decimal = Decimal::from_parts(5, 0, 0, false, 0);
/// How far the way back may differ from the way there, as the price moves by
/// itself on both days.
const SAME_FACTOR: Decimal = Decimal::from_parts(12, 0, 0, false, 1);
/// Nor does it go this far by a split, a dividend or anything else.
const BEYOND_ANY_EVENT: Decimal = Decimal::from_parts(1000, 0, 0, false, 0);
/// After a pause of more than a year, this much is enough.
const FAR: Decimal = Decimal::from_parts(3, 0, 0, false, 0);
const LONG_PAUSE_DAYS: i32 = 365;
/// No share in the United States stays without prices for longer than this.
pub const SYMBOL_PAUSE_DAYS: i32 = 30;

/// Gives the days of `bars` from before the share was listed. They belong to an
/// older share, often one that used the same symbol. A new share starts on both
/// exchanges on one day, so this is the case when the history of the `other`
/// exchange starts on the day on which a long pause ends here.
///
/// Both must be whole histories, oldest first.
pub fn before_listing(bars: &[DailyBar], other: &[DailyBar]) -> Vec<HeldBar> {
    let Some(listed) = other.first().map(|bar| bar.day) else {
        return Vec::new();
    };
    let restart = bars
        .windows(2)
        .position(|two| two[1].day == listed && days_between(two) > LONGEST_BREAK_DAYS);
    let older = restart.map_or(&[][..], |place| &bars[..=place]);
    older
        .iter()
        .map(|bar| HeldBar {
            day: bar.day,
            reason: format!(
                "the close of {} is from before {listed}, when this share started on NSE and BSE",
                bar.close
            ),
        })
        .collect()
}

/// Gives the days of `bars`, which are oldest first, that do not fit.
///
/// `confirmed` are the days on which another exchange had the same price. So
/// they belong to this share, whatever happened during a pause after them.
pub fn out_of_place(bars: &[DailyBar], confirmed: &[Date], market: Market) -> Vec<HeldBar> {
    let jump = match market {
        Market::India => JUMP,
        Market::UnitedStates => JUMP_WITHOUT_LIMITS,
    };
    let first_confirmed = confirmed.iter().min();
    let restart = |step: &Step| {
        let limit = if step.days > LONG_PAUSE_DAYS {
            FAR
        } else if step.days > LONGEST_BREAK_DAYS {
            ABSURD
        } else {
            BEYOND_ANY_EVENT
        };
        let is_confirmed = first_confirmed.is_some_and(|first| *first < bars[step.place].day);
        size(step.factor) >= limit && (limit == BEYOND_ANY_EVENT || !is_confirmed)
    };
    let start = steps(bars).rfind(restart).map_or(0, |step| step.place);
    let mut held: Vec<HeldBar> = bars[..start]
        .iter()
        .map(|bar| HeldBar {
            day: bar.day,
            reason: before_a_restart(bar, &bars[start]),
        })
        .collect();

    let jumps: Vec<Step> = steps(bars)
        .filter(|step| step.place > start && step.days <= LONGEST_BREAK_DAYS && step.is_jump(jump))
        .collect();
    // The newest prices are right, so the pairs are looked for from the end.
    let mut rest = &jumps[..];
    while let [before @ .., there, back] = rest {
        let both = there.factor.checked_mul(back.factor);
        if both.is_none_or(|both| size(both) > SAME_FACTOR) {
            rest = &rest[..rest.len() - 1];
            continue;
        }
        rest = before;
        let (first, last) = (bars[there.place].day, bars[back.place - 1].day);
        held.extend(bars[there.place..back.place].iter().map(|bar| HeldBar {
            day: bar.day,
            reason: jumped_and_back(bar, there.factor, first, last),
        }));
    }
    held.sort_by_key(|held| held.day);
    held
}

/// The first of these days, which are oldest first, after the last pause that
/// is long enough for the symbol to have gone to another company.
///
/// Exchanges in the United States give symbols away again, and stop the trading
/// of a share only for a few days. The prices from before belong to another
/// share: until January 2022 META was a small fund.
pub fn new_owner_since(days: &[Date]) -> Option<Date> {
    let pauses = |two: &&[Date]| (two[1] - two[0]).get_days() > SYMBOL_PAUSE_DAYS;
    days.windows(2).rfind(pauses).map(|two| two[1])
}

/// The day of the last jump of the price, for whatever reason.
pub fn last_jump(bars: &[DailyBar]) -> Option<Date> {
    let jump = steps(bars).rfind(|step| step.is_jump(JUMP))?;
    Some(bars[jump.place].day)
}

struct Step {
    /// The place of the day that the step leads to.
    place: usize,
    /// The opening price as a multiple of the close before it.
    factor: Decimal,
    /// The days since the day before.
    days: i32,
    /// Not just one step of the price of a share that costs next to nothing.
    notable: bool,
}

impl Step {
    fn is_jump(&self, limit: Decimal) -> bool {
        self.notable && size(self.factor) >= limit
    }
}

fn steps(bars: &[DailyBar]) -> impl DoubleEndedIterator<Item = Step> {
    bars.windows(2).enumerate().map(|(place, two)| Step {
        place: place + 1,
        factor: divide(two[1].open, two[0].close),
        days: days_between(two),
        notable: (two[1].open - two[0].close).abs() > NOTABLE,
    })
}

fn days_between(two: &[DailyBar]) -> i32 {
    (two[1].day - two[0].day).get_days()
}

fn before_a_restart(bar: &DailyBar, next: &DailyBar) -> String {
    format!(
        "the close of {} does not fit the prices that start at {} on {}",
        bar.close, next.open, next.day
    )
}

fn jumped_and_back(bar: &DailyBar, factor: Decimal, first: Date, last: Date) -> String {
    let (times, way) = if factor > Decimal::ONE {
        (factor, "high")
    } else {
        (size(factor), "low")
    };
    format!(
        "the close of {} is on a wrong scale: all prices from {first} to {last} are about {} times too {way}",
        bar.close,
        times.round_dp(1).normalize()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_symbol_can_change_its_owner() {
        let day = |raw: &str| -> Date { raw.parse().unwrap() };
        let days = ["2021-05-03", "2021-07-01", "2022-01-28", "2022-06-09"].map(day);
        assert_eq!(new_owner_since(&days), Some(day("2022-06-09")));
        assert_eq!(new_owner_since(&days[..2]), Some(day("2021-07-01")));
        assert_eq!(new_owner_since(&days[3..]), None);
        let month = ["2022-06-09", "2022-07-09"].map(day);
        assert_eq!(new_owner_since(&month), None);
    }

    /// Days in a row from 1 April 2025 with these prices, or with a pause of
    /// 100 days at each 0.
    fn bars(closes: &[&str]) -> Vec<DailyBar> {
        let mut day = Date::constant(2025, 4, 1);
        let mut bars = Vec::new();
        for close in closes {
            let close: Decimal = close.parse().unwrap();
            if close.is_zero() {
                day = day.saturating_add(jiff::ToSpan::days(100));
                continue;
            }
            bars.push(DailyBar {
                day,
                open: close,
                high: close,
                low: close,
                close,
                volume: 100,
            });
            day = day.tomorrow().unwrap();
        }
        bars
    }

    fn days(held: &[HeldBar]) -> Vec<i8> {
        held.iter().map(|held| held.day.day()).collect()
    }

    /// As in 2021 for a real share that trades on NSE only.
    #[test]
    fn a_jump_that_is_taken_back_is_wrong() {
        let held = out_of_place(
            &bars(&["8", "8.4", "42", "45", "41.7", "8.25", "8.3"]),
            &[],
            Market::India,
        );
        assert_eq!(days(&held), [3, 4, 5]);
        assert_eq!(
            held[0].reason,
            "the close of 42 is on a wrong scale: all prices from 2025-04-03 to 2025-04-05 \
             are about 5 times too high"
        );
        let held = out_of_place(&bars(&["100", "10", "100"]), &[], Market::India);
        assert!(held[0].reason.ends_with("10 times too low"));
        // As for a real share: high and low by turns, and low at the end.
        let held = out_of_place(
            &bars(&["30", "300", "301", "31", "305", "28", "40", "410", "38"]),
            &[],
            Market::India,
        );
        assert_eq!(days(&held), [2, 3, 5, 8]);
    }

    #[test]
    fn other_jumps_prove_nothing() {
        for closes in [
            // A demerger, and a rise much later.
            &["240", "120", "118", "121"][..],
            &["100", "50", "51", "160"],
            // A limit of 20% a day, up and down again.
            &["10", "12", "14.4", "12", "10"],
            // One step up and down again.
            &["0.05", "0.1", "0.05"],
            // A pause during which much can happen.
            &["10", "0", "40", "41"],
            &["10"],
            &[],
        ] {
            assert_eq!(
                out_of_place(&bars(closes), &[], Market::India),
                [],
                "{closes:?}"
            );
        }
    }

    #[test]
    fn prices_from_before_a_pause_can_belong_to_something_else() {
        let held = out_of_place(
            &bars(&["646", "640", "0", "6.5", "6.8"]),
            &[],
            Market::India,
        );
        assert_eq!(days(&held), [1, 2]);
        assert_eq!(
            held[1].reason,
            "the close of 640 does not fit the prices that start at 6.5 on 2025-07-12"
        );
        // Real: a share that was suspended for almost two years.
        let suspended = bars(&["646", "640", "0", "6.5", "6.8"]);
        assert_eq!(
            out_of_place(&suspended, &[suspended[1].day], Market::India),
            []
        );
        assert_eq!(
            out_of_place(&suspended, &[suspended[2].day], Market::India).len(),
            2
        );
        // Real, on both exchanges: 0.15 one day and 527 the next.
        let held = out_of_place(&bars(&["0.15", "0.15", "527", "578"]), &[], Market::India);
        assert_eq!(days(&held), [1, 2]);
        // A special dividend of nearly the whole price, or 100 shares made one.
        assert_eq!(
            out_of_place(&bars(&["717", "9", "900", "910"]), &[], Market::India),
            []
        );
    }

    /// As for many companies that were listed from 2020 on.
    #[test]
    fn prices_from_before_the_listing_are_wrong() {
        let here = bars(&["66", "65", "0", "512", "520"]);
        let held = before_listing(&here, &here[2..]);
        assert_eq!(days(&held), [1, 2]);
        assert_eq!(
            held[0].reason,
            "the close of 66 is from before 2025-07-12, when this share started on NSE and BSE"
        );
        // A share that came to the other exchange later, or a pause on both.
        assert_eq!(before_listing(&here, &here[3..]), []);
        assert_eq!(before_listing(&here, &here[1..]), []);
        assert_eq!(before_listing(&here, &[]), []);
        assert_eq!(before_listing(&[], &here), []);
    }

    #[test]
    fn absurd_prices_do_not_panic() {
        let max = Decimal::MAX.to_string();
        let tiny = Decimal::from_i128_with_scale(1, 28).to_string();
        out_of_place(&bars(&[&max, &tiny, &max, "0", &tiny]), &[], Market::India);
    }

    /// Real moves of small companies in 2021 were as large as this.
    #[test]
    fn shares_without_limits_may_double_and_halve() {
        let wild = bars(&["10", "24", "11", "10.5"]);
        assert_eq!(days(&out_of_place(&wild, &[], Market::India)), [2]);
        assert!(out_of_place(&wild, &[], Market::UnitedStates).is_empty());
        let wrong = bars(&["100", "10", "100"]);
        assert_eq!(days(&out_of_place(&wrong, &[], Market::UnitedStates)), [2]);
    }
}
