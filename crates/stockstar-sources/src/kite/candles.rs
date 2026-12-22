use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::value::RawValue;
use stockstar_core::{DailyBar, HeldBar, parse_date};

use super::KiteError;

#[derive(Deserialize)]
pub(super) struct Candles<'a> {
    #[serde(borrow)]
    candles: Vec<Candle<'a>>,
}

/// Time, open, high, low, close and volume. Prices stay as the text that Kite
/// sent, so they never pass through a floating point number.
#[derive(Deserialize)]
struct Candle<'a>(
    &'a str,
    #[serde(borrow)] &'a RawValue,
    #[serde(borrow)] &'a RawValue,
    #[serde(borrow)] &'a RawValue,
    #[serde(borrow)] &'a RawValue,
    u64,
);

impl Candles<'_> {
    /// Checks that the days are the ones asked for, in order and without
    /// repeats. Days with impossible prices are set aside.
    pub(super) fn into_bars(
        self,
        first: Date,
        last: Date,
    ) -> Result<(Vec<DailyBar>, Vec<HeldBar>), KiteError> {
        let mut bars = Vec::with_capacity(self.candles.len());
        let mut held = Vec::new();
        let mut previous = None;
        for candle in self.candles {
            let bar = candle.into_bar()?;
            let day = bar.day;
            if day < first || day > last {
                return Err(bad(format!("{day} is outside {first} to {last}")));
            }
            if previous.is_some_and(|previous| previous >= day) {
                return Err(bad(format!("{day} is repeated or out of order")));
            }
            previous = Some(day);
            match bar.problem() {
                None => bars.push(bar),
                Some(reason) => held.push(HeldBar {
                    day,
                    reason: reason.to_owned(),
                }),
            }
        }
        Ok((bars, held))
    }
}

impl Candle<'_> {
    fn into_bar(self) -> Result<DailyBar, KiteError> {
        let Self(time, open, high, low, close, volume) = self;
        // A daily candle is stamped with midnight in India.
        let day = time
            .strip_suffix("T00:00:00+0530")
            .and_then(parse_date)
            .ok_or_else(|| bad("a daily price has an unexpected time".to_owned()))?;
        let price = |raw: &RawValue| {
            Decimal::from_str_exact(raw.get())
                .map(|price| price.normalize())
                .map_err(|_| bad(format!("a price on {day} is not a plain number")))
        };
        Ok(DailyBar {
            day,
            open: price(open)?,
            high: price(high)?,
            low: price(low)?,
            close: price(close)?,
            volume,
        })
    }
}

fn bad(reason: String) -> KiteError {
    KiteError::BadResponse(reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(candles: &str) -> Result<(Vec<DailyBar>, Vec<HeldBar>), KiteError> {
        let text = format!(r#"{{"candles":[{candles}]}}"#);
        let parsed: Candles = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
        parsed.into_bars(Date::constant(2025, 4, 1), Date::constant(2025, 4, 30))
    }

    #[test]
    fn prices_are_exact() {
        let (bars, held) =
            read(r#"["2025-04-01T00:00:00+0530",1386.4,1388,1381.05,1385.10,788]"#).unwrap();
        assert_eq!(held, []);
        assert_eq!(bars[0].day.to_string(), "2025-04-01");
        assert_eq!(bars[0].open.to_string(), "1386.4");
        assert_eq!(bars[0].low.to_string(), "1381.05");
        assert_eq!(
            (bars[0].close.to_string().as_str(), bars[0].volume),
            ("1385.1", 788)
        );
    }

    #[test]
    fn impossible_days_are_held() {
        let (bars, held) = read(
            r#"["2025-04-01T00:00:00+0530",10,12,9,11,5],["2025-04-02T00:00:00+0530",10,12,9,0,5]"#,
        )
        .unwrap();
        assert_eq!((bars.len(), held.len()), (1, 1));
        assert_eq!(held[0].day.to_string(), "2025-04-02");
    }

    #[test]
    fn odd_responses_are_refused() {
        let good = |day: &str| format!(r#"["{day}T00:00:00+0530",10,12,9,11,5]"#);
        let cases = [
            good("2025-05-01"),
            [good("2025-04-02"), good("2025-04-02")].join(","),
            [good("2025-04-02"), good("2025-04-01")].join(","),
            r#"["2025-04-01T09:15:00+0530",10,12,9,11,5]"#.to_owned(),
            r#"["2025-04-01T00:00:00+0000",10,12,9,11,5]"#.to_owned(),
            r#"["2025-04-01T00:00:00+0530","10",12,9,11,5]"#.to_owned(),
            r#"["2025-04-01T00:00:00+0530",null,12,9,11,5]"#.to_owned(),
            r#"["2025-04-01T00:00:00+0530",10,12,9,11]"#.to_owned(),
        ];
        for case in cases {
            assert!(read(&case).is_err(), "{case}");
        }
    }
}
