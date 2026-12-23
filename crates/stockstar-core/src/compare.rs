//! Compares the prices of one share on two exchanges.
//!
//! The same share cannot trade at half its price a street away, so a long
//! distance between the two means that one history is wrong, usually because a
//! split was applied on one side only. Shares that hardly trade do drift apart
//! for real, so a price is called wrong only when three things come together:
//! the distance keeps one ratio, one exchange jumped to it, and the other one
//! did not. The exchange that jumped is the wrong one.
//!
//! Some histories also begin with the prices of something else, from before the
//! share was listed there. Those are far away without any fixed ratio, and end
//! by meeting the price of the other exchange, which moved without a break.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::{DailyBar, HeldBar};

/// Prices further apart than this do not agree.
const APART: Decimal = Decimal::from_parts(115, 0, 0, false, 2);
/// Five steps of the price, which moves by 0.05 at least for most shares. Below
/// this a share of 0.20 would be far apart from one of 0.25.
pub(crate) const NOTABLE: Decimal = Decimal::from_parts(25, 0, 0, false, 2);
/// A move of at least this size counts as a jump.
const JUMP: Decimal = Decimal::from_parts(115, 0, 0, false, 2);
/// A jump that trading cannot explain, as exchanges stop most shares at 20%.
const IMPOSSIBLE: Decimal = Decimal::from_parts(122, 0, 0, false, 2);
/// The other exchange moved by less than this on the same days.
const CALM: Decimal = Decimal::from_parts(107, 0, 0, false, 2);
/// How far the ratio may move around its middle while the scale is wrong.
pub(crate) const SAME_RATIO: Decimal = Decimal::from_parts(106, 0, 0, false, 2);
/// All days of a stretch that belongs to something else are at least this far
/// apart. Prices that drift apart for real begin close together.
const FOREIGN: Decimal = Decimal::from_parts(15, 0, 0, false, 1);
/// No share is worth this many times more after a pause, so then even a price
/// from before the pause shows which side is right.
pub(crate) const ABSURD: Decimal = Decimal::from_parts(10, 0, 0, false, 0);
/// Longer without a price, the share was not traded there.
pub(crate) const LONGEST_BREAK_DAYS: i32 = 30;
/// A stretch of this many days with one ratio is on a wrong scale for sure,
/// even when the price also moved by itself on the day on which it ends.
const VERY_LONG: usize = 20;
/// Exchanges stop most shares at a fall of 20%, which has the size 1.25.
const BEYOND_THE_LIMIT: Decimal = Decimal::from_parts(126, 0, 0, false, 2);
/// Below this many days, only an impossible jump on both sides is proof.
const LONG_ENOUGH: usize = 3;

/// A day on which the two exchanges are far apart, and nothing shows which one
/// is right. The price is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disputed {
    pub day: Date,
    pub close: Decimal,
    pub other_close: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Comparison {
    /// The days with a price on both exchanges and the close on the other one,
    /// without the days on which that one is wrong.
    pub days: Vec<(Date, Decimal)>,
    /// Days on which this exchange's price is wrong.
    pub wrong: Vec<HeldBar>,
    pub disputed: Vec<Disputed>,
}

/// One day with a price on both exchanges.
#[derive(Clone, Copy)]
struct Pair {
    /// The place of the day in the bars that are checked.
    place: usize,
    close: Decimal,
    /// The place of the day in the bars of the other exchange.
    other_place: usize,
    other: Decimal,
}

impl Pair {
    fn ratio(&self) -> Decimal {
        divide(self.close, self.other)
    }

    fn is_apart(&self) -> bool {
        size(self.ratio()) > APART && (self.close - self.other).abs() > NOTABLE
    }

    /// The same day seen from the other exchange.
    fn swapped(&self) -> Self {
        Self {
            place: self.other_place,
            close: self.other,
            other_place: self.place,
            other: self.close,
        }
    }
}

/// Checks `bars` against the `other` exchange. Both are oldest first.
pub fn compare(bars: &[DailyBar], other: &[DailyBar]) -> Comparison {
    let places: BTreeMap<Date, usize> = other
        .iter()
        .enumerate()
        .map(|(place, bar)| (bar.day, place))
        .collect();
    let pairs: Vec<Pair> = bars
        .iter()
        .enumerate()
        .filter_map(|(place, bar)| {
            let other_place = *places.get(&bar.day)?;
            Some(Pair {
                place,
                close: bar.close,
                other_place,
                other: other[other_place].close,
            })
        })
        .collect();
    let mut result = Comparison {
        days: pairs
            .iter()
            .map(|pair| (bars[pair.place].day, pair.other))
            .collect(),
        ..Comparison::default()
    };
    let mut start = 0;
    while start < pairs.len() {
        let apart = pairs[start..].iter().take_while(|pair| pair.is_apart());
        let length = apart.count();
        if length == 0 {
            start += 1;
            continue;
        }
        let run = &pairs[start..start + length];
        let before = start.checked_sub(1).map(|i| pairs[i]);
        let after = pairs.get(start + length).copied();
        let swapped: Vec<Pair> = run.iter().map(Pair::swapped).collect();
        let [far_before, far_after] = [before, after].map(|pair| pair.map(|pair| pair.swapped()));
        if is_wrong_scale(bars, run, before, after) {
            result.wrong.extend(hold(bars, run, before, after, false));
        } else if is_foreign(bars, other, run, before, after) {
            result.wrong.extend(hold(bars, run, before, after, true));
        } else if is_wrong_scale(other, &swapped, far_before, far_after)
            || is_foreign(other, bars, &swapped, far_before, far_after)
        {
            let days: BTreeSet<Date> = run.iter().map(|pair| bars[pair.place].day).collect();
            result.days.retain(|(day, _)| !days.contains(day));
        } else {
            result.disputed.extend(run.iter().map(|pair| Disputed {
                day: bars[pair.place].day,
                close: pair.close,
                other_close: pair.other,
            }));
        }
        start += length;
    }
    result
}

/// Whether these days are on a wrong scale on this exchange, and not on the
/// other one.
fn is_wrong_scale(
    bars: &[DailyBar],
    run: &[Pair],
    before: Option<Pair>,
    after: Option<Pair>,
) -> bool {
    let mut ratios: Vec<Decimal> = run.iter().map(Pair::ratio).collect();
    ratios.sort();
    let middle = ratios[ratios.len() / 2];
    let same_ratio = |ratio: &Decimal| size(divide(*ratio, middle)) <= SAME_RATIO;
    if !ratios.iter().all(same_ratio) {
        return false;
    }
    let (first, last) = (run[0], run[run.len() - 1]);
    let starts = before.map(|before| (before, first));
    let ends = after.map(|after| (last, after));
    let steps: Vec<(Pair, Pair)> = starts.into_iter().chain(ends).collect();
    let short = run.len() < LONG_ENOUGH;
    let limit = if short { IMPOSSIBLE } else { JUMP };
    let only_here = |(from, to): &(Pair, Pair)| {
        let here = size(divide(to.close, from.close));
        let there = size(divide(to.other, from.other));
        // Next to a jump to twice the price, a normal day's move is calm too.
        let calm = CALM.max(Decimal::ONE + divide(here - Decimal::ONE, Decimal::from(4)));
        // A share that trades once a week can move as far step by step.
        let at_once = bars[from.place..=to.place]
            .windows(2)
            .any(|two| size(divide(two[1].close, two[0].close)) >= limit);
        here >= limit && at_once && there <= calm
    };
    // Both prices moved, but the scale of the other one ends without a break.
    let more_here = |(from, to): &(Pair, Pair)| {
        let here = size(divide(to.close, from.close));
        let there = size(divide(to.other, from.other));
        let ratio = divide(from.ratio(), to.ratio());
        let much_more = here - Decimal::ONE >= (there - Decimal::ONE) * Decimal::from(3);
        size(ratio) >= JUMP
            && here > there
            && (much_more || here >= BEYOND_THE_LIMIT && there < BEYOND_THE_LIMIT)
    };
    if run.len() >= VERY_LONG && !steps.is_empty() && steps.iter().all(more_here) {
        return true;
    }
    // One side is enough only when the jump there is beyond doubt.
    let proven = steps.len() == 2
        || (!short
            && steps
                .iter()
                .any(|(from, to)| size(divide(to.close, from.close)) >= IMPOSSIBLE));
    proven && steps.iter().all(only_here)
}

/// Whether these days hold the prices of something else on this exchange.
fn is_foreign(
    bars: &[DailyBar],
    other: &[DailyBar],
    run: &[Pair],
    before: Option<Pair>,
    after: Option<Pair>,
) -> bool {
    let distances = run.iter().map(|pair| size(pair.ratio()));
    let nearest = distances.min().unwrap_or_default();
    // The newest days get more to compare with soon.
    if nearest < FOREIGN || (after.is_none() && run.len() < LONG_ENOUGH) {
        return false;
    }
    let (first, last) = (run[0], run[run.len() - 1]);
    let starts = before.map(|before| (before, first, before));
    let ends = after.map(|after| (last, after, after));
    let mut steps = starts.into_iter().chain(ends).peekable();
    let most = IMPOSSIBLE.max(Decimal::ONE + divide(nearest - Decimal::ONE, Decimal::from(4)));
    let jumps = |two: &[DailyBar]| size(divide(two[1].close, two[0].close)) >= most;
    let pauses = |two: &[DailyBar]| (two[1].day - two[0].day).get_days() > LONGEST_BREAK_DAYS;
    steps.peek().is_some()
        && steps.all(|(from, to, agreed)| {
            let mut here = bars[from.place..=to.place].windows(2);
            let mut there = other[from.other_place..=to.other_place].windows(2);
            size(agreed.ratio()) <= APART
                && here.any(|two| jumps(two) || pauses(two))
                && !there.any(|two| jumps(two) || (pauses(two) && nearest < ABSURD))
        })
}

/// Lists the days of the run, and the days next to it on which only this
/// exchange traded, as far as they are on the same scale.
fn hold(
    bars: &[DailyBar],
    run: &[Pair],
    before: Option<Pair>,
    after: Option<Pair>,
    foreign: bool,
) -> Vec<HeldBar> {
    let (mut first, mut last) = (run[0].place, run[run.len() - 1].place);
    let lowest = before.map_or(0, |pair| pair.place + 1);
    let highest = after.map_or(bars.len(), |pair| pair.place);
    let limit = if foreign { FOREIGN } else { JUMP };
    let joined = |a: usize, b: usize| {
        size(divide(bars[a].close, bars[b].close)) < limit
            && (bars[b].day - bars[a].day).get_days() <= LONGEST_BREAK_DAYS
    };
    while first > lowest && joined(first - 1, first) {
        first -= 1;
    }
    while last + 1 < highest && joined(last, last + 1) {
        last += 1;
    }
    let other = |place: usize| run.iter().find(|pair| pair.place == place);
    (first..=last)
        .map(|place| HeldBar {
            day: bars[place].day,
            reason: match other(place) {
                Some(pair) if foreign => format!(
                    "the close of {} does not belong to this share: it was {} on BSE",
                    pair.close, pair.other
                ),
                None if foreign => format!(
                    "the close of {} does not belong to this share, as on the days next to it",
                    bars[place].close
                ),
                Some(pair) => format!(
                    "the close of {} is on a wrong scale: it was {} on BSE",
                    pair.close, pair.other
                ),
                None => format!(
                    "the close of {} is on the wrong scale of the days next to it",
                    bars[place].close
                ),
            },
        })
        .collect()
}

/// How far a ratio is from one, whichever way it goes.
pub(crate) fn size(ratio: Decimal) -> Decimal {
    ratio.max(divide(Decimal::ONE, ratio))
}

/// Prices are above zero, so only an absurd size fails; that counts as far
/// apart.
pub(crate) fn divide(a: Decimal, b: Decimal) -> Decimal {
    a.checked_div(b).unwrap_or(Decimal::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Days in a row from 1 April 2025 with these closes; 0 means no trade.
    fn bars(closes: &[&str]) -> Vec<DailyBar> {
        let days = Date::constant(2025, 4, 1).series(jiff::ToSpan::day(1));
        let closes = closes.iter().map(|raw| raw.parse::<Decimal>().unwrap());
        days.zip(closes)
            .filter(|(_, close)| !close.is_zero())
            .map(|(day, close)| DailyBar {
                day,
                open: close,
                high: close,
                low: close,
                close,
                volume: 100,
            })
            .collect()
    }

    fn wrong_days(result: &Comparison) -> Vec<i8> {
        result.wrong.iter().map(|held| held.day.day()).collect()
    }

    #[test]
    fn small_differences_agree() {
        let result = compare(&bars(&["100", "102", "99"]), &bars(&["101", "101", "100"]));
        assert_eq!(result.days.len(), 3);
        assert_eq!((result.wrong, result.disputed), (vec![], vec![]));
    }

    /// As in 2022 for a real share: doubled on NSE for some weeks, then back.
    #[test]
    fn a_doubled_stretch_is_wrong() {
        let here = bars(&["39", "74", "75", "0", "76", "72", "60", "31", "31"]);
        let there = bars(&["39", "37", "37.5", "37", "0", "36", "30", "31", "31"]);
        let result = compare(&here, &there);
        assert_eq!(wrong_days(&result), [2, 3, 5, 6, 7]);
        assert_eq!(
            result.wrong[0].reason,
            "the close of 74 is on a wrong scale: it was 37 on BSE"
        );
        assert!(result.wrong[2].reason.contains("days next to it"));
        assert_eq!(result.disputed, []);
    }

    /// A split that only the other exchange has applied to the past.
    #[test]
    fn an_unadjusted_start_is_wrong() {
        let here = bars(&["1000", "1010", "990", "1000", "100", "101"]);
        let there = bars(&["0", "101", "99", "100", "100", "101"]);
        assert_eq!(wrong_days(&compare(&here, &there)), [1, 2, 3, 4]);
        // Seen from the other side, nothing here is wrong, and the wrong days
        // there prove nothing.
        let result = compare(&there, &here);
        assert_eq!((result.wrong, result.disputed), (vec![], vec![]));
        assert_eq!(result.days.len(), 2);
    }

    /// As for a real share whose bonus of 2018 is missing on BSE.
    #[test]
    fn a_normal_move_next_to_a_big_jump_does_not_hide_it() {
        let here = bars(&["107", "340", "341", "316", "315"]);
        let there = bars(&["217", "675", "675", "313", "315"]);
        let result = compare(&there, &here);
        assert_eq!(wrong_days(&result), [1, 2, 3]);
        assert_eq!(compare(&here, &there).wrong, []);
    }

    /// As for two real shares whose bonus is missing on BSE. The price moved by
    /// itself on the day of the bonus.
    #[test]
    fn a_long_stretch_can_end_on_a_day_with_news() {
        for (before, after) in [("147.23", "170.45"), ("146", "152")] {
            let mut here = [before; 25];
            here[24] = after;
            let mut there = ["219"; 25];
            there[24] = after;
            let (here, there) = (bars(&here), bars(&there));
            assert_eq!(compare(&there, &here).wrong.len(), 24);
            let result = compare(&here, &there);
            assert_eq!((result.wrong.len(), result.disputed.len()), (0, 0));
        }
    }

    #[test]
    fn one_wrong_day_needs_a_jump_on_both_sides() {
        let there = bars(&["50", "50", "50"]);
        let spike = compare(&bars(&["50", "500", "50"]), &there);
        assert_eq!(wrong_days(&spike), [2]);
        let still_open = compare(&bars(&["50", "50", "500"]), &there);
        assert_eq!((still_open.wrong.len(), still_open.disputed.len()), (0, 1));
    }

    /// As for several shares that came to NSE after BSE.
    #[test]
    fn a_start_with_the_prices_of_something_else_is_wrong() {
        let here = bars(&["1006", "1010", "980", "0", "0", "101", "102"]);
        let there = bars(&["95", "80", "88", "95", "100", "101", "103"]);
        let result = compare(&here, &there);
        assert_eq!(wrong_days(&result), [1, 2, 3]);
        assert!(
            result.wrong[0]
                .reason
                .contains("does not belong to this share")
        );
        // Seen from the other side, these days prove nothing.
        let result = compare(&there, &here);
        assert_eq!((result.wrong, result.disputed), (vec![], vec![]));
        assert_eq!(result.days.len(), 2);
        // One such day is enough at the start, but not at the end.
        let here = bars(&["158", "85", "84"]);
        let there = bars(&["79", "85", "84"]);
        assert_eq!(wrong_days(&compare(&here, &there)), [1]);
    }

    /// The price here meets the other one by chance after a long break.
    #[test]
    fn a_break_ends_a_stretch_of_something_else() {
        let long_ago = |mut bars: Vec<DailyBar>| {
            for bar in &mut bars[..3] {
                bar.day = bar.day.saturating_sub(jiff::ToSpan::days(100));
            }
            bars
        };
        let here = long_ago(bars(&["98", "99", "97", "98", "99"]));
        let mut there = long_ago(bars(&["30", "31", "33", "98", "99"]));
        assert_eq!(compare(&here, &there).disputed.len(), 3);
        // Now with prices during the break, which rise little by little.
        let days = there[2].day.series(jiff::ToSpan::day(1)).skip(1).take(99);
        let rise = days.enumerate().map(|(index, day)| DailyBar {
            day,
            close: Decimal::from(33 + index * 65 / 99),
            ..there[2].clone()
        });
        let rise: Vec<_> = rise.collect();
        there.splice(3..3, rise);
        let result = compare(&here, &there);
        assert_eq!((result.wrong.len(), result.disputed.len()), (3, 0));
    }

    /// One step up or down is a lot for a share that costs next to nothing.
    #[test]
    fn single_steps_of_the_price_are_not_judged() {
        let here = bars(&["0.2", "0.25", "0.25", "0.25", "0.2"]);
        let result = compare(&here, &bars(&["0.2", "0.2", "0.2", "0.2", "0.2"]));
        assert_eq!((result.wrong, result.disputed), (vec![], vec![]));
    }

    #[test]
    fn real_disagreements_are_kept_and_named() {
        // A thinly traded share drifts away without a fixed ratio.
        let drift = compare(
            &bars(&["10", "13", "14", "16", "18", "11"]),
            &bars(&["10", "10", "10", "10", "10", "10"]),
        );
        assert_eq!((drift.wrong.len(), drift.disputed.len()), (0, 4));
        // Here the price fell in small steps on days without a price there.
        let steps = compare(
            &bars(&["40", "37", "34", "31", "32", "31", "31", "40"]),
            &bars(&["40", "0", "0", "40", "41", "40", "40", "40"]),
        );
        assert_eq!((steps.wrong.len(), steps.disputed.len()), (0, 4));
        // A demerger hits both exchanges, by different amounts.
        let demerger = compare(
            &bars(&["240", "26", "25", "24", "23"]),
            &bars(&["240", "36", "34", "33", "23"]),
        );
        assert_eq!(demerger.wrong, []);
    }

    #[test]
    fn absurd_prices_do_not_panic() {
        let max = Decimal::MAX.to_string();
        let tiny = Decimal::from_i128_with_scale(1, 28).to_string();
        let result = compare(&bars(&[&max, &tiny, &max]), &bars(&[&tiny, &max, &tiny]));
        assert_eq!(result.days.len(), 3);
        assert_eq!(compare(&[], &[]), Comparison::default());
    }
}
