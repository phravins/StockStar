//! Finds prices in one history that do not fit the rest of it. This also works
//! for shares that trade on one exchange only.
//!
//! A single jump proves nothing here, as a demerger can halve a price
//! overnight. A jump that is later taken back by the same factor does, and so
//! does a price from before a long pause that is many times too high or low.

use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::{
    DailyBar, HeldBar,
    compare::{ABSURD, LONGEST_BREAK_DAYS, NOTABLE, SAME_RATIO, divide, size},
};

/// From one day to the next no share goes this far by trading.
const JUMP: Decimal = Decimal::from_parts(19, 0, 0, false, 1);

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
        .position(|two| two[1].day == listed && is_pause(two));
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
pub fn out_of_place(bars: &[DailyBar]) -> Vec<HeldBar> {
    let mut restart = steps(bars).filter(|step| step.pause && size(step.factor) >= ABSURD);
    let start = restart.next_back().map_or(0, |step| step.place);
    let mut held: Vec<HeldBar> = bars[..start]
        .iter()
        .map(|bar| HeldBar {
            day: bar.day,
            reason: before_a_pause(bar, &bars[start]),
        })
        .collect();

    let mut jumps = steps(bars)
        .filter(|step| step.place > start && !step.pause && step.is_jump())
        .peekable();
    while let Some(there) = jumps.next() {
        let returns = |back: &Step| {
            back.factor
                .checked_mul(there.factor)
                .is_some_and(|both| size(both) <= SAME_RATIO)
        };
        let Some(back) = jumps.next_if(returns) else {
            continue;
        };
        let (first, last) = (bars[there.place].day, bars[back.place - 1].day);
        held.extend(bars[there.place..back.place].iter().map(|bar| HeldBar {
            day: bar.day,
            reason: jumped_and_back(bar, there.factor, first, last),
        }));
    }
    held
}

/// Whether the price jumps anywhere, for whatever reason.
pub fn has_jump(bars: &[DailyBar]) -> bool {
    steps(bars).any(|step| step.is_jump())
}

struct Step {
    /// The place of the day that the step leads to.
    place: usize,
    /// The opening price as a multiple of the close before it.
    factor: Decimal,
    pause: bool,
    /// Not just one step of the price of a share that costs next to nothing.
    notable: bool,
}

impl Step {
    fn is_jump(&self) -> bool {
        self.notable && size(self.factor) >= JUMP
    }
}

fn steps(bars: &[DailyBar]) -> impl DoubleEndedIterator<Item = Step> {
    bars.windows(2).enumerate().map(|(place, two)| Step {
        place: place + 1,
        factor: divide(two[1].open, two[0].close),
        pause: is_pause(two),
        notable: (two[1].open - two[0].close).abs() > NOTABLE,
    })
}

fn is_pause(two: &[DailyBar]) -> bool {
    (two[1].day - two[0].day).get_days() > LONGEST_BREAK_DAYS
}

fn before_a_pause(bar: &DailyBar, next: &DailyBar) -> String {
    format!(
        "the close of {} does not belong to this share: after a pause it starts at {} on {}",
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
        "the close of {} is on a wrong scale: all prices from {first} to {last} are {} times too {way}",
        bar.close,
        times.round_dp(1).normalize()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let held = out_of_place(&bars(&["8", "8.4", "42", "45", "41.7", "8.25", "8.3"]));
        assert_eq!(days(&held), [3, 4, 5]);
        assert_eq!(
            held[0].reason,
            "the close of 42 is on a wrong scale: all prices from 2025-04-03 to 2025-04-05 \
             are 5 times too high"
        );
        let held = out_of_place(&bars(&["100", "10", "100"]));
        assert!(held[0].reason.ends_with("10 times too low"));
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
            assert_eq!(out_of_place(&bars(closes)), [], "{closes:?}");
        }
    }

    #[test]
    fn prices_from_before_a_pause_can_belong_to_something_else() {
        let held = out_of_place(&bars(&["646", "640", "0", "6.5", "6.8"]));
        assert_eq!(days(&held), [1, 2]);
        assert_eq!(
            held[1].reason,
            "the close of 640 does not belong to this share: after a pause it starts at 6.5 \
             on 2025-07-12"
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
        out_of_place(&bars(&[&max, &tiny, &max, "0", &tiny]));
    }
}
