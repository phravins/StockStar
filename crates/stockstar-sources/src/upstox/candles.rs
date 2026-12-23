use std::collections::BTreeSet;

use jiff::civil::{Date, Time};
use rust_decimal::Decimal;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::value::RawValue;
use stockstar_core::{DailyBar, HeldBar, last_jump, parse_date};

use super::UpstoxError;

/// With this many contradicting days, a history mixes two shares.
const MIXED: usize = 3;

#[derive(Deserialize)]
pub(super) struct Candles<'a> {
    #[serde(borrow)]
    candles: Vec<Candle<'a>>,
}

/// Time, open, high, low, close, volume and open interest. Prices stay as the
/// text that Upstox sent, so they never pass through a floating point number.
#[derive(Deserialize)]
struct Candle<'a>(
    &'a str,
    #[serde(borrow)] &'a RawValue,
    #[serde(borrow)] &'a RawValue,
    #[serde(borrow)] &'a RawValue,
    #[serde(borrow)] &'a RawValue,
    i64,
    IgnoredAny,
);

impl Candles<'_> {
    /// Gives the days oldest first, after checking that they are the ones asked
    /// for. Days with impossible prices are set aside.
    pub(super) fn into_bars(
        self,
        first: Date,
        last: Date,
    ) -> Result<(Vec<DailyBar>, Vec<HeldBar>), UpstoxError> {
        let days = self.candles.into_iter().map(Candle::into_bar);
        let mut days = days.collect::<Result<Vec<_>, _>>()?;
        let overflown: BTreeSet<Date> = days
            .iter()
            .filter(|(_, volume)| volume.is_none())
            .map(|(bar, _)| bar.day)
            .collect();
        let mut days: Vec<DailyBar> = days.drain(..).map(|(bar, _)| bar).collect();
        // Upstox sends the newest day first.
        days.sort_by_key(|bar| bar.day);
        // Most shares have 31 December 2015 twice, with the same prices.
        days.dedup();
        let twice = days.windows(2).filter(|pair| pair[0].day == pair[1].day);
        let twice: BTreeSet<Date> = twice.map(|pair| pair[0].day).collect();
        days.dedup_by_key(|bar| bar.day);
        if let Some(bar) = days.iter().find(|bar| bar.day < first || bar.day > last) {
            return Err(bad(format!("{} is outside {first} to {last}", bar.day)));
        }
        // Either price can come on the other days of a mix, which ends with the
        // last jump from one to the other.
        let mixed_until = twice.last().filter(|_| twice.len() >= MIXED).copied();
        let mixed_until = mixed_until.max(mixed_until.and(last_jump(&days)));
        let mut bars = Vec::with_capacity(days.len());
        let mut held = Vec::new();
        for bar in days {
            let problem = if twice.contains(&bar.day) {
                // Real: prices of something else among those of the share.
                Some("there are two different prices for this day")
            } else if mixed_until.is_some_and(|until| bar.day < until) {
                Some("the history mixes the prices of two shares until some time after this day")
            } else if overflown.contains(&bar.day) {
                // Real: a volume of more than two thousand million that ran over.
                Some("the volume is negative")
            } else {
                bar.problem()
            };
            match problem {
                None => bars.push(bar),
                Some(reason) => held.push(HeldBar {
                    day: bar.day,
                    reason: reason.to_owned(),
                }),
            }
        }
        Ok((bars, held))
    }
}

impl Candle<'_> {
    /// Gives no volume when it is negative.
    fn into_bar(self) -> Result<(DailyBar, Option<u64>), UpstoxError> {
        let Self(time, open, high, low, close, volume, _) = self;
        // A day is stamped with midnight in India or, in most histories from
        // 2016 to 2018, with the time of its first trade.
        let day = time
            .strip_suffix("+05:30")
            .and_then(|local| local.split_once('T'))
            .filter(|(_, time)| time.len() == 8 && time.parse::<Time>().is_ok())
            .and_then(|(day, _)| parse_date(day))
            .ok_or_else(|| bad("a daily price has an unexpected time".to_owned()))?;
        let price = |raw: &RawValue| {
            Decimal::from_str_exact(raw.get())
                .map(|price| price.normalize())
                .map_err(|_| bad(format!("a price on {day} is not a plain number")))
        };
        let volume = u64::try_from(volume).ok();
        let bar = DailyBar {
            day,
            open: price(open)?,
            high: price(high)?,
            low: price(low)?,
            close: price(close)?,
            volume: volume.unwrap_or(0),
        };
        Ok((bar, volume))
    }
}

fn bad(reason: String) -> UpstoxError {
    UpstoxError::BadResponse(reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(candles: &str) -> Result<(Vec<DailyBar>, Vec<HeldBar>), UpstoxError> {
        let text = format!(r#"{{"candles":[{candles}]}}"#);
        let parsed: Candles = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
        parsed.into_bars(Date::constant(2025, 4, 1), Date::constant(2025, 4, 30))
    }

    #[test]
    fn prices_are_exact_and_oldest_first() {
        let (bars, held) = read(
            r#"["2025-04-02T00:00:00+05:30",10,12,9,11,5,0],
               ["2025-04-01T00:00:00+05:30",1386.4,1388.0,1381.05,1385.10,788,0]"#,
        )
        .unwrap();
        assert_eq!((held.len(), bars.len()), (0, 2));
        assert_eq!(bars[0].day.to_string(), "2025-04-01");
        assert_eq!(bars[0].open.to_string(), "1386.4");
        assert_eq!(bars[0].low.to_string(), "1381.05");
        assert_eq!(
            (bars[0].close.to_string().as_str(), bars[0].volume),
            ("1385.1", 788)
        );
    }

    /// The shape of real histories around the years 2016 to 2018.
    #[test]
    fn the_time_of_the_first_trade_does_not_matter() {
        let (bars, held) = read(
            r#"["2025-04-03T09:51:00+05:30",11,12,9,11,5,0],
               ["2025-04-02T09:15:00+05:30",10,12,9,11,5,0],
               ["2025-04-02T00:00:00+05:30",10,12,9,11,5,0],
               ["2025-04-01T00:00:00+05:30",10,12,9,11,5,0]"#,
        )
        .unwrap();
        let days: Vec<_> = bars.iter().map(|bar| bar.day.to_string()).collect();
        assert_eq!(days, ["2025-04-01", "2025-04-02", "2025-04-03"]);
        assert_eq!(held, []);
    }

    #[test]
    fn a_volume_that_ran_over_is_held() {
        let (bars, held) = read(r#"["2025-04-01T00:00:00+05:30",9,9,9,9,-1798967296,0]"#).unwrap();
        assert_eq!((bars.len(), held.len()), (0, 1));
        assert_eq!(held[0].reason, "the volume is negative");
    }

    #[test]
    fn impossible_days_are_held() {
        let (bars, held) = read(
            r#"["2025-04-02T00:00:00+05:30",10,12,9,0,5,0],
               ["2025-04-01T00:00:00+05:30",10,12,9,11,5,0]"#,
        )
        .unwrap();
        assert_eq!((bars.len(), held.len()), (1, 1));
        assert_eq!(held[0].day.to_string(), "2025-04-02");
    }

    /// Real: one share had the prices of something else on some of its days.
    #[test]
    fn a_day_with_two_prices_is_held() {
        let (bars, held) = read(
            r#"["2025-04-02T09:15:00+05:30",10,12,9,10,5,0],
               ["2025-04-02T00:00:00+05:30",10,12,9,11,5,0],
               ["2025-04-01T00:00:00+05:30",10,12,9,11,5,0]"#,
        )
        .unwrap();
        assert_eq!((bars.len(), held.len()), (1, 1));
        assert_eq!(held[0].day.to_string(), "2025-04-02");
        assert_eq!(
            held[0].reason,
            "there are two different prices for this day"
        );
    }

    #[test]
    fn a_mix_of_two_shares_is_held_until_it_ends() {
        let row = |day: u32, price: u32| {
            format!(r#"["2025-04-{day:02}T00:00:00+05:30",{price},{price},{price},{price},5,0]"#)
        };
        let closes = [
            (1, 50),
            (2, 50),
            (2, 13),
            (3, 50),
            (3, 13),
            (4, 13),
            (5, 50),
            (5, 13),
            (6, 13),
            (7, 50),
            (8, 20),
            (9, 20),
        ];
        let rows: Vec<_> = closes.map(|(day, price)| row(day, price)).into();
        let (bars, held) = read(&rows.join(",")).unwrap();
        let days: Vec<_> = bars.iter().map(|bar| bar.day.day()).collect();
        assert_eq!((days, held.len()), (vec![8, 9], 7));
        assert!(held[0].reason.starts_with("the history mixes"));
    }

    #[test]
    fn odd_responses_are_refused() {
        let good = |day: &str| format!(r#"["{day}T00:00:00+05:30",10,12,9,11,5,0]"#);
        let cases = [
            good("2025-05-01"),
            r#"["2025-04-01T25:15:00+05:30",10,12,9,11,5,0]"#.to_owned(),
            r#"["2025-04-01+05:30",10,12,9,11,5,0]"#.to_owned(),
            r#"["2025-04-01T00:00:00+00:00",10,12,9,11,5,0]"#.to_owned(),
            r#"["2025-04-01T00:00:00+05:30","10",12,9,11,5,0]"#.to_owned(),
            r#"["2025-04-01T00:00:00+05:30",null,12,9,11,5,0]"#.to_owned(),
            r#"["2025-04-01T00:00:00+05:30",10,12,9,11]"#.to_owned(),
        ];
        for case in cases {
            assert!(read(&case).is_err(), "{case}");
        }
    }
}
