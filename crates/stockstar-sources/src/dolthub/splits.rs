//! Brings past prices to the scale of today.
//!
//! The database has prices as they were traded, and a list of splits. That list
//! has some splits twice, with the day of the announcement or of the record
//! next to the day on which the price moved. So a split counts only when the
//! prices show it.

use jiff::civil::Date;
use rust_decimal::Decimal;
use stockstar_core::DailyBar;

/// One old share became `factor` new ones before trading began on `day`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    pub day: Date,
    pub factor: Decimal,
}

/// Prices move by as much as this overnight by themselves, so a smaller split
/// cannot be seen in them.
const VISIBLE: Decimal = Decimal::from_parts(125, 0, 0, false, 2);
/// Two entries with one factor within this many days are the same split.
const SAME_SPLIT_DAYS: i32 = 60;

/// Changes `bars`, which are oldest first. Splits outside of them do nothing.
/// Gives the splits that counted, oldest first.
pub(super) fn apply(bars: &mut [DailyBar], splits: &[Split]) -> Vec<Split> {
    let mut shown: Vec<(usize, &Split, Decimal)> = splits
        .iter()
        .filter_map(|split| {
            let place = bars.partition_point(|bar| bar.day < split.day);
            let (before, after) = (bars.get(place.checked_sub(1)?)?, bars.get(place)?);
            let moved = before.close.checked_div(after.open)?;
            let left = size(moved.checked_div(split.factor)?)?;
            let seen = size(split.factor)? < VISIBLE || left < size(moved)?;
            seen.then_some((place, split, left))
        })
        .collect();
    // The better fit of two entries comes first.
    shown.sort_by_key(|(place, _, left)| (*left, std::cmp::Reverse(*place)));
    let mut used: Vec<(usize, &Split)> = Vec::new();
    for (place, split, _) in shown {
        let again = |(_, other): &(usize, &Split)| {
            let days = (other.day - split.day).get_days().abs();
            other.factor == split.factor && days <= SAME_SPLIT_DAYS
        };
        if !used.iter().any(again) {
            used.push((place, split));
        }
    }
    used.sort_by_key(|(_, split)| split.day);
    for (place, split) in &used {
        for bar in &mut bars[..*place] {
            scale(bar, split.factor);
        }
    }
    used.into_iter().map(|(_, split)| split.clone()).collect()
}

/// More splits than any share has in the years that are fetched.
const MOST_LATER_SPLITS: usize = 8;

/// Brings prices from before the `stored` ones to their scale, which is the
/// one after all later splits. Which of those count shows on the days that are
/// in both. If no choice of them fits, the bars stay as they are.
pub(super) fn to_scale_of(stored: &[DailyBar], bars: &mut [DailyBar], splits: &[Split]) {
    let Some(last) = bars.last().map(|bar| bar.day) else {
        return;
    };
    let known: Vec<(&DailyBar, &DailyBar)> = bars
        .iter()
        .filter_map(|bar| Some((bar, stored.iter().find(|stored| stored.day == bar.day)?)))
        .collect();
    let later = splits.iter().filter(|split| split.day > last);
    let later: Vec<Decimal> = later
        .map(|split| split.factor)
        .take(MOST_LATER_SPLITS)
        .collect();
    let choices = (0..1_usize << later.len()).filter_map(|choice| {
        let chosen = later.iter().enumerate();
        let mut chosen = chosen.filter(|(place, _)| choice >> place & 1 == 1);
        chosen.try_fold(Decimal::ONE, |all, (_, factor)| all.checked_mul(*factor))
    });
    let fits = |factor: &Decimal| {
        known.iter().all(|(bar, stored)| {
            let mut bar = (*bar).clone();
            scale(&mut bar, *factor);
            round(&mut bar);
            bar.same_prices(stored)
        })
    };
    let factor = choices.into_iter().find(fits);
    if let Some(factor) = factor.filter(|factor| !known.is_empty() && *factor != Decimal::ONE) {
        bars.iter_mut().for_each(|bar| scale(bar, factor));
    }
}

fn scale(bar: &mut DailyBar, factor: Decimal) {
    for price in [&mut bar.open, &mut bar.high, &mut bar.low, &mut bar.close] {
        *price = price.checked_div(factor).unwrap_or(*price);
    }
    let volume = Decimal::from(bar.volume).checked_mul(factor);
    let volume = volume.and_then(|volume| u64::try_from(volume.round()).ok());
    bar.volume = volume.unwrap_or(bar.volume);
}

/// Four decimals, as in the database. Done at the end, so that two splits do
/// not round twice.
pub(super) fn round(bar: &mut DailyBar) {
    for price in [&mut bar.open, &mut bar.high, &mut bar.low, &mut bar.close] {
        *price = price.round_dp(4).normalize();
    }
}

/// How far a ratio is from one, in either direction.
fn size(ratio: Decimal) -> Option<Decimal> {
    if ratio < Decimal::ONE {
        Decimal::ONE.checked_div(ratio)
    } else {
        Some(ratio)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(closes: &[&str]) -> Vec<DailyBar> {
        let mut day = Date::constant(2022, 6, 1);
        let mut bars = Vec::new();
        for close in closes {
            let close: Decimal = close.parse().unwrap();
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

    fn adjusted(closes: &[&str], splits: &[(&str, &str)]) -> Vec<String> {
        let mut bars = bars(closes);
        let splits: Vec<Split> = splits
            .iter()
            .map(|(day, factor)| Split {
                day: day.parse().unwrap(),
                factor: factor.parse().unwrap(),
            })
            .collect();
        apply(&mut bars, &splits);
        bars.iter_mut().for_each(round);
        bars.iter().map(|bar| bar.close.to_string()).collect()
    }

    #[test]
    fn a_split_brings_older_prices_to_the_new_scale() {
        let split = [("2022-06-03", "4")];
        assert_eq!(
            adjusted(&["400", "404", "100", "102"], &split),
            ["100", "101", "100", "102"]
        );
        // Eight old shares became one.
        let split = [("2022-06-02", "0.125")];
        assert_eq!(adjusted(&["12.5", "101"], &split), ["100", "101"]);
        // Thirds are rounded once.
        let two = [("2022-06-02", "3"), ("2022-06-03", "7")];
        assert_eq!(
            adjusted(&["1000", "333", "47.5"], &two),
            ["47.619", "47.5714", "47.5"]
        );
    }

    /// Two large companies are listed like this in the database.
    #[test]
    fn a_split_that_is_listed_twice_counts_once() {
        let twice = [("2022-06-02", "20"), ("2022-06-04", "20")];
        assert_eq!(
            adjusted(&["2400", "2380", "2440", "124", "125"], &twice),
            ["120", "119", "122", "124", "125"]
        );
        // A small one cannot be seen, so the better fit is taken.
        let twice = [("2022-06-02", "1.05"), ("2022-06-04", "1.05")];
        assert_eq!(
            adjusted(&["105", "105", "105", "100"], &twice),
            ["100", "100", "100", "100"]
        );
    }

    #[test]
    fn older_prices_come_to_the_scale_of_the_stored_ones() {
        // Listed twice, and a third one that never happened.
        let split = |day: &str, factor: i64| Split {
            day: day.parse().unwrap(),
            factor: factor.into(),
        };
        let splits = [
            split("2023-01-02", 4),
            split("2023-01-10", 4),
            split("2024-01-02", 10),
            split("2024-05-02", 3),
        ];
        let known = |closes: &[&str]| bars(closes).split_off(2);
        let closes = |stored: &[DailyBar]| -> Vec<String> {
            let mut bars = bars(&["396", "400", "404", "408.1"]);
            to_scale_of(stored, &mut bars, &splits);
            bars.iter_mut().for_each(round);
            bars.iter().map(|bar| bar.close.to_string()).collect()
        };
        let stored = known(&["0", "0", "10.1", "10.2025"]);
        assert_eq!(closes(&stored), ["9.9", "10", "10.1", "10.2025"]);
        // Nothing explains these, and there are none in the last case.
        let odd = known(&["0", "0", "10.1", "11"]);
        assert_eq!(closes(&odd), ["396", "400", "404", "408.1"]);
        assert_eq!(closes(&[]), ["396", "400", "404", "408.1"]);
    }

    #[test]
    fn a_split_that_the_prices_do_not_show_is_left_out() {
        assert_eq!(
            adjusted(&["100", "101", "99"], &[("2022-06-02", "10")]),
            ["100", "101", "99"]
        );
        for outside in ["2022-05-30", "2022-06-01", "2023-01-01"] {
            assert_eq!(adjusted(&["100", "101"], &[(outside, "2")]), ["100", "101"]);
        }
    }
}
