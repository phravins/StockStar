//! How many shares of a company one listed share stands for.
//!
//! Companies from other countries often list depositary shares in the United
//! States, and one of those can stand for several shares or for a part of one.
//! The name on the list of the exchange often says so, in many ways.

use rust_decimal::Decimal;

/// What the name of a listed share says about the shares behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Represents {
    /// One listed share stands for so many shares of the company.
    Shares(Decimal),
    /// It is a depositary share, and the name does not say for how many.
    Unstated,
    /// The name does not say what kind of share it is.
    Unknown,
}

/// Words that name a depositary share.
const DEPOSITARY: [&str; 7] = [
    "depositary",
    "depository",
    "ads",
    "adss",
    "adr",
    "adrs",
    "ads's",
];
/// Words after which an exchange means the share of the company itself. "Common
/// stock" is not among them: lists also call depositary shares of large foreign
/// companies so, one of which stands for six or ten shares.
const ITSELF: [&str; 4] = [
    "ordinary share",
    "common share",
    "registry share",
    "voting share",
];
/// Words that can stand before the number.
const BEFORE_NUMBER: [&str; 7] = ["the", "right", "to", "receive", "a", "an", "of"];

impl Represents {
    pub fn from_name(name: &str) -> Self {
        let name = name.to_lowercase();
        let is_depositary = name
            .split(|c: char| c.is_whitespace() || "(),.".contains(c))
            .any(|word| DEPOSITARY.contains(&word) || word.ends_with("depositary"));
        if !is_depositary {
            let is_itself = ITSELF.iter().any(|words| name.contains(words));
            return if is_itself {
                Self::Shares(Decimal::ONE)
            } else {
                Self::Unknown
            };
        }
        let places = name.match_indices("rep").map(|(place, _)| place);
        places
            .filter(|place| !name[..*place].ends_with(char::is_alphabetic))
            .find_map(|place| stated(&name[..place], &name[place..]))
            .map_or(Self::Unstated, Self::Shares)
    }
}

/// Reads "two" from "each representing two shares", and two thirds from "every
/// three of which represent two shares".
fn stated(before: &str, from: &str) -> Option<Decimal> {
    let (verb, after) = from.split_once(char::is_whitespace)?;
    if !matches!(
        verb,
        "rep" | "represent" | "represents" | "representing" | "representing," | "rep."
    ) {
        return None;
    }
    let words = words(after);
    let skipped = words
        .iter()
        .take_while(|word| BEFORE_NUMBER.contains(word))
        .count();
    let shares = number(&words[skipped..])?;
    // Only what belongs to this phrase: "every two (2) of which".
    let starts = ["share", "shares", "each", "every", ","];
    let start = starts
        .iter()
        .filter_map(|word| Some(before.rfind(word)? + word.len()))
        .max()
        .unwrap_or(0);
    let listed = number(&self::words(&before[start..])).unwrap_or(Decimal::ONE);
    let ratio = shares.checked_div(listed)?;
    (ratio > Decimal::ZERO).then_some(ratio)
}

fn words(text: &str) -> Vec<&str> {
    let breaks = |c: char| c.is_whitespace() || c == '-';
    text.split(breaks).filter(|word| !word.is_empty()).collect()
}

/// Reads the number that the text starts with. Digits in brackets repeat the
/// words before them, and count.
fn number(words: &[&str]) -> Option<Decimal> {
    let in_brackets = |word: &&&str| word.starts_with('(') && word.contains(')');
    let spelled = words.iter().take_while(|word| spelled(word).is_some());
    let next = words.get(spelled.count());
    if let Some(number) = next.filter(in_brackets) {
        return digits(number.trim_matches(|c: char| "(),".contains(c)));
    }
    digits(words.first()?).or_else(|| all_spelled(words))
}

/// Reads "1.2", "2,000", "1/2" and "5/9th".
fn digits(word: &str) -> Option<Decimal> {
    let word = word.trim_end_matches(|c: char| c.is_alphabetic() || "),".contains(c));
    let whole = |text: &str| text.replace(',', "").parse::<Decimal>().ok();
    match word.split_once('/') {
        Some((part, parts)) => whole(part)?.checked_div(whole(parts)?),
        None => whole(word),
    }
}

/// What a word does to the number so far.
#[derive(Clone, Copy)]
enum Word {
    Add(u32),
    Times(u32),
    Parts(u32),
}

fn spelled(word: &str) -> Option<Word> {
    use Word::{Add, Parts, Times};
    const SMALL: [&str; 20] = [
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    if let Some(place) = SMALL.iter().position(|small| *small == word) {
        return Some(Add(place as u32 + 1));
    }
    Some(match word {
        "thirty" => Add(30),
        "forty" => Add(40),
        "fifty" => Add(50),
        "sixty" => Add(60),
        "seventy" => Add(70),
        "eighty" => Add(80),
        "ninety" => Add(90),
        "hundred" => Times(100),
        "thousand" => Times(1000),
        "half" => Parts(2),
        "third" | "thirds" => Parts(3),
        "fourth" | "quarter" => Parts(4),
        "fifth" | "fifths" => Parts(5),
        "tenth" | "tenths" => Parts(10),
        _ => return None,
    })
}

fn all_spelled(words: &[&str]) -> Option<Decimal> {
    let mut sum: Option<Decimal> = None;
    for word in words.iter().map_while(|word| spelled(word)) {
        let so_far = sum.unwrap_or(Decimal::ZERO);
        sum = Some(match word {
            Word::Add(small) => so_far + Decimal::from(small),
            Word::Times(size) => so_far.max(Decimal::ONE) * Decimal::from(size),
            Word::Parts(parts) => so_far.max(Decimal::ONE) / Decimal::from(parts),
        });
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wording is from real names, and the companies are made up.
    #[test]
    fn reads_the_number_in_every_wording() {
        let cases = [
            ("(Each representing ten Ordinary Shares)", "10"),
            (", each represents eight", "8"),
            (", each representing sixteen Class A", "16"),
            (
                "(each representing one hundred (100) Ordinary Shares)",
                "100",
            ),
            (
                "(each representing sixty-thousand (60,000) Ordinary Shares)",
                "60000",
            ),
            (
                ", each representing three hundred sixty (360) Class A",
                "360",
            ),
            (", each representing thirty-five", "35"),
            (
                "(each representing two thousand shares of Common Stock)",
                "2000",
            ),
            ("(each representing 1.2 shares of Common Stock)", "1.2"),
            (
                "(Each representing 1/4th of a share of Common Stock)",
                "0.25",
            ),
            ("(each representing 1/2 of a share of Common Stock)", "0.5"),
            ("(Each representing one-fifth of an Ordinary Share)", "0.2"),
            (
                ", each representing the right to receive one (1) Class A",
                "1",
            ),
            (
                "(each representing the right to receive 10 Class A Shares)",
                "10",
            ),
            ("(each two representing three Ordinary Shares)", "1.5"),
            ("(every five of which represent two Class A Shares)", "0.4"),
            (", every two (2) ADSs representing one (1) Class A", "0.5"),
            (" representing fifteen Class A", "15"),
            (
                " Representing Common Stock (Each representing 50 shares)",
                "50",
            ),
        ];
        for (words, expected) in cases {
            let name = format!("51Example Group American Depositary Shares{words}");
            let expected = Represents::Shares(expected.parse().unwrap());
            assert_eq!(Represents::from_name(&name), expected, "{name}");
        }
        let short = "EXAMPLE S.A.-SAMPLE ADS (REP 2 ORD SHARES)";
        assert_eq!(
            Represents::from_name(short),
            Represents::Shares(Decimal::TWO)
        );
    }

    #[test]
    fn a_name_without_the_number_gives_none() {
        for name in [
            "Example N.V. ADS",
            "Example Limited American Depositary Shs",
            "Example Reports Ltd. ADR",
            "Example S.A. American Depositary Shares, each representing",
        ] {
            assert_eq!(Represents::from_name(name), Represents::Unstated, "{name}");
        }
        for name in [
            "Example Limited",
            "Example Group AG",
            "Example Motor Corporation Common Stock",
            "Adsorb Republic Inc.",
        ] {
            assert_eq!(Represents::from_name(name), Represents::Unknown, "{name}");
        }
        for name in [
            "Example Ltd. Ordinary Shares (Israel)",
            "Example N.V. New York Registry Shares",
        ] {
            let one = Represents::Shares(Decimal::ONE);
            assert_eq!(Represents::from_name(name), one, "{name}");
        }
    }
}
