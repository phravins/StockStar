//! Adds up what a company has borrowed.
//!
//! No single tag stands for all borrowings. Most companies tag the long-term
//! part, what of it is due within a year, and short-term loans, but some of the
//! tags overlap. Only sums that count nothing twice are used, and a missing tag
//! never stands for zero where another one hints at more debt.

use rust_decimal::Decimal;

const LATER: [&str; 2] = [
    "LongTermDebtNoncurrent",
    "LongTermDebtAndCapitalLeaseObligations",
];
const DUE: [&str; 2] = [
    "LongTermDebtCurrent",
    "LongTermDebtAndCapitalLeaseObligationsCurrent",
];
/// Both parts of the long-term debt.
const LONG: [&str; 2] = [
    "LongTermDebt",
    "LongTermDebtAndCapitalLeaseObligationsIncludingCurrentMaturities",
];
/// All that is due within a year.
const ALL_DUE: &str = "DebtCurrent";
/// Commercial paper is a part of the short-term borrowings.
const SHORT: [&str; 2] = ["ShortTermBorrowings", "CommercialPaper"];
/// Short-term loans that can be a part of the other tags or come on top.
const UNCLEAR: [&str; 8] = [
    "NotesPayableCurrent",
    "LinesOfCreditCurrent",
    "OtherShortTermBorrowings",
    "SecuredDebtCurrent",
    "ConvertibleNotesPayableCurrent",
    "ConvertibleDebtCurrent",
    "LoansPayableCurrent",
    "BankOverdrafts",
];
const COMBINED: &str = "DebtLongtermAndShorttermCombinedAmount";

/// Every tag that is looked at.
pub(super) const TAGS: &[&str] = &[
    LATER[0], LATER[1], DUE[0], DUE[1], LONG[0], LONG[1], ALL_DUE, SHORT[0], SHORT[1], UNCLEAR[0],
    UNCLEAR[1], UNCLEAR[2], UNCLEAR[3], UNCLEAR[4], UNCLEAR[5], UNCLEAR[6], UNCLEAR[7], COMBINED,
];

type Part = (&'static str, Decimal);

/// All borrowings on one day, and the tags they are the sum of.
pub(super) fn total(value: impl Fn(&str) -> Option<Decimal>) -> Option<(Decimal, String)> {
    let one = |name: &'static str| value(name).map(|value| (name, value));
    let first = |names: &[&'static str]| names.iter().find_map(|name| one(name));
    let combined = || sum(&[one(COMBINED)?]);
    let (later, long) = (first(&LATER), first(&LONG));
    if let (Some(later), Some(due)) = (later, one(ALL_DUE)) {
        return sum(&[later, due]);
    }
    let short = first(&SHORT);
    let is_unclear = || UNCLEAR.iter().any(|name| value(name) > Some(Decimal::ZERO));
    if short.is_none() && is_unclear() {
        return combined();
    }
    let mut parts: Vec<Part> = match (later, first(&DUE), long) {
        (Some(later), Some(due), _) => vec![later, due],
        // The whole cannot be less than its part.
        (Some(later), None, Some(long)) if long.1 >= later.1 => vec![long],
        (None, _, Some(long)) => vec![long],
        _ => return combined(),
    };
    parts.extend(short);
    sum(&parts)
}

fn sum(parts: &[Part]) -> Option<(Decimal, String)> {
    let all = parts.iter().try_fold(Decimal::ZERO, |sum, (_, value)| {
        (*value >= Decimal::ZERO).then(|| sum.checked_add(*value))?
    })?;
    let names: Vec<&str> = parts.iter().map(|(name, _)| *name).collect();
    Some((all, format!("us-gaap:{}", names.join(" + "))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total_of(tags: &[(&str, i64)]) -> Option<(String, String)> {
        let find = |name: &str| {
            let tag = tags.iter().find(|(tag, _)| *tag == name);
            tag.map(|(_, value)| Decimal::from(*value))
        };
        total(find).map(|(sum, tags)| (sum.to_string(), tags.replace("us-gaap:", "")))
    }

    fn sum_of(tags: &[(&str, i64)]) -> Option<String> {
        total_of(tags).map(|(sum, _)| sum)
    }

    #[test]
    fn the_parts_are_added_up_once() {
        let (later, due, long) = (
            ("LongTermDebtNoncurrent", 80),
            ("LongTermDebtCurrent", 12),
            ("LongTermDebt", 92),
        );
        let paper = ("CommercialPaper", 8);
        let (sum, tags) = total_of(&[later, due, long, paper]).unwrap();
        assert_eq!(sum, "100");
        assert_eq!(
            tags,
            "LongTermDebtNoncurrent + LongTermDebtCurrent + CommercialPaper"
        );
        // Commercial paper is inside of the short-term borrowings.
        let short = ("ShortTermBorrowings", 9);
        assert_eq!(sum_of(&[later, due, paper, short]).unwrap(), "101");
        // One tag for all that is due comes first.
        assert_eq!(
            sum_of(&[later, due, paper, ("DebtCurrent", 20)]).unwrap(),
            "100"
        );
        assert_eq!(sum_of(&[later, long]).unwrap(), "92");
        assert_eq!(sum_of(&[long, paper]).unwrap(), "100");
        assert_eq!(sum_of(&[long]).unwrap(), "92");
    }

    #[test]
    fn a_part_that_is_not_clear_gives_no_sum() {
        let later = ("LongTermDebtNoncurrent", 80);
        assert_eq!(sum_of(&[]), None);
        // What is due within a year is not stated.
        assert_eq!(sum_of(&[later]), None);
        assert_eq!(sum_of(&[later, ("CommercialPaper", 8)]), None);
        assert_eq!(sum_of(&[later, ("LongTermDebt", 70)]), None);
        // Notes can be a part of the current debt or come on top.
        let due = ("LongTermDebtCurrent", 12);
        let notes = ("NotesPayableCurrent", 5);
        assert_eq!(sum_of(&[later, due, notes]), None);
        assert_eq!(
            sum_of(&[later, due, ("NotesPayableCurrent", 0)]).unwrap(),
            "92"
        );
        let combined = ("DebtLongtermAndShorttermCombinedAmount", 97);
        assert_eq!(sum_of(&[later, due, notes, combined]).unwrap(), "97");
        assert_eq!(sum_of(&[later, ("LongTermDebtCurrent", -12)]), None);
    }
}
