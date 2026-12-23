use rust_decimal::{Decimal, RoundingStrategy};

/// How the digits of large numbers stand in groups, which differs by country.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Digits {
    /// 3,32,861
    Indian,
    /// 332,861
    Thousands,
}

impl Digits {
    pub fn group(self, value: Decimal, places: u32) -> String {
        match self {
            Self::Indian => group_indian(value, places),
            Self::Thousands => group_thousands(value, places),
        }
    }
}

/// A fixed number of decimals with Indian digit groups, for example
/// 3,32,861.00.
pub fn group_indian(value: Decimal, places: u32) -> String {
    // The last three digits stand together, then groups of two.
    group(value, places, |left| {
        left == 3 || (left > 3 && left % 2 == 1)
    })
}

/// A fixed number of decimals with groups of three digits, for example
/// 416,161.00.
pub fn group_thousands(value: Decimal, places: u32) -> String {
    group(value, places, |left| left.is_multiple_of(3))
}

/// Puts a comma where `comma` says so for the number of digits that are left.
fn group(value: Decimal, places: u32, comma: impl Fn(usize) -> bool) -> String {
    let rounded = value.round_dp_with_strategy(places, RoundingStrategy::MidpointAwayFromZero);
    let text = format!("{:.*}", places as usize, rounded.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    if rounded.is_sign_negative() && !rounded.is_zero() {
        out.push('-');
    }
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && comma(whole.len() - index) {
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

    #[test]
    fn groups_digits_by_thousands() {
        let cases = [
            ("999", 2, "999.00"),
            ("-416161", 2, "-416,161.00"),
            ("1234567.5", 0, "1,234,568"),
        ];
        for (raw, places, expected) in cases {
            assert_eq!(group_thousands(raw.parse().unwrap(), places), expected);
        }
    }
}
