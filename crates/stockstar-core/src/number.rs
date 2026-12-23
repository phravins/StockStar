use rust_decimal::{Decimal, RoundingStrategy};

/// A fixed number of decimals with Indian digit groups, for example
/// 3,32,861.00.
pub fn group_indian(value: Decimal, places: u32) -> String {
    let rounded = value.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
    let text = format!("{:.*}", places as usize, rounded.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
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
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_digits_the_indian_way() {
        let cases = [
            ("0", 2, "0.00"),
            ("999", 2, "999.00"),
            ("1000", 2, "1,000.00"),
            ("332861", 2, "3,32,861.00"),
            ("-12345678.905", 2, "-1,23,45,678.91"),
            ("-0.001", 2, "0.00"),
            ("1234567.5", 0, "12,34,568"),
        ];
        for (raw, places, expected) in cases {
            assert_eq!(group_indian(raw.parse().unwrap(), places), expected);
        }
    }
}
