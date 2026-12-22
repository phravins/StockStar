use rust_decimal::{Decimal, RoundingStrategy};
use stockstar_core::{Currency, Figure, Metric, MetricKind, Period, PeriodLength};

/// Writes a figure for reading: rupee amounts in crore, everything else in full.
pub fn amount(figure: &Figure) -> String {
    let per_share =
        figure.metric.kind() == MetricKind::PerShare || figure.metric == Metric::FaceValue;
    match (figure.currency == Currency::INR, per_share) {
        (true, true) => format!("INR {}", group_indian(figure.value)),
        (true, false) => {
            let crore = figure.value / Decimal::from(10_000_000);
            format!("INR {} cr", group_indian(crore))
        }
        (false, _) => format!("{} {}", figure.currency, figure.value),
    }
}

/// Two decimals with Indian digit groups, for example 3,32,861.00.
pub fn group_indian(value: Decimal) -> String {
    let rounded = value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    let text = format!("{:.2}", rounded.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, "00"));
    let mut out = String::new();
    if rounded.is_sign_negative() && !rounded.is_zero() {
        out.push('-');
    }
    for (index, digit) in whole.chars().enumerate() {
        let left = whole.len() - index;
        // The last three digits stand together, then groups of two.
        if index > 0 && (left == 3 || (left > 3 && left % 2 == 1)) {
            out.push(',');
        }
        out.push(digit);
    }
    out + "." + fraction
}

pub fn period_title(period: &Period) -> String {
    let end = period.end().strftime("%-d %b %Y");
    let length = match period.length() {
        None => return format!("At {end}"),
        Some(PeriodLength::Quarter) => "Quarter",
        Some(PeriodLength::HalfYear) => "Half year",
        Some(PeriodLength::NineMonths) => "Nine months",
        Some(PeriodLength::Year) => "Year",
        Some(PeriodLength::Other) => return format!("Period {period}"),
    };
    format!("{length} to {end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_digits_the_indian_way() {
        let cases = [
            ("0", "0.00"),
            ("999", "999.00"),
            ("1000", "1,000.00"),
            ("332861", "3,32,861.00"),
            ("-12345678.905", "-1,23,45,678.91"),
            ("-0.001", "0.00"),
        ];
        for (raw, expected) in cases {
            assert_eq!(group_indian(raw.parse().unwrap()), expected);
        }
    }

    #[test]
    fn titles_periods() {
        let title = |raw: &str| period_title(&raw.parse().unwrap());
        assert_eq!(title("2025-04-01..2025-06-30"), "Quarter to 30 Jun 2025");
        assert_eq!(title("2024-04-01..2025-03-31"), "Year to 31 Mar 2025");
        assert_eq!(title("2025-03-31"), "At 31 Mar 2025");
    }
}
