//! Says in words what a rating found. Every sentence follows from the points
//! by a fixed rule, and none of them says to buy or to sell.

use rust_decimal::{Decimal, RoundingStrategy, prelude::ToPrimitive};
use stockstar_core::{
    Market, Metric, SourceKind,
    rating::{Assessment, Factor, FactorScore, Measure, Reading, Score, Verdict},
    to_india_time,
};

use super::{Beyond, company::Company, theme::Tone};
use crate::commands::results::FromService;

pub struct Suggestion {
    pub tone: Tone,
    pub title: &'static str,
    pub text: String,
}

pub fn suggestion(assessment: &Assessment) -> Suggestion {
    let (stars, capped) = match &assessment.verdict {
        Verdict::Rated { stars, capped, .. } => (*stars, *capped),
        Verdict::NotRated { reasons } => {
            return Suggestion {
                tone: Tone::Neutral,
                title: "No rating",
                text: match reasons.len() {
                    1 => "One thing is missing or wrong, and it is never guessed.".to_owned(),
                    count => {
                        format!("{count} things are missing or wrong, and they are never guessed.")
                    }
                },
            };
        }
    };
    let (tone, title) = match stars {
        4.. => (Tone::Good, "Worth a closer look"),
        3 => (Tone::Middling, "A mixed picture"),
        _ => (Tone::Bad, "Weak by these rules"),
    };
    let text = if capped {
        "The latest year ended with a loss, so it gets no more than 2 stars.".to_owned()
    } else {
        in_short(assessment)
    };
    Suggestion { tone, title, text }
}

/// Sets the results against the price.
fn in_short(assessment: &Assessment) -> String {
    let tone = |factor| Tone::of_points(points_of(assessment, factor).unwrap_or(3.0));
    let (results, price) = (tone(Factor::Performance), tone(Factor::Valuation));
    let results_are = match results {
        Tone::Good => "Results are strong",
        Tone::Bad => "Results are weak",
        _ => "Results are fair",
    };
    let price_is = match price {
        Tone::Good => "the price is low for them",
        Tone::Bad => "the price is high for them",
        _ => "the price is in the middle",
    };
    let same_way = results == price || results == Tone::Middling || price == Tone::Middling;
    let link = if same_way { "and" } else { "but" };
    let risk = match tone(Factor::Risk) {
        Tone::Bad => " The risk is high.",
        _ => "",
    };
    format!("{results_are}, {link} {price_is}.{risk}")
}

/// How a company in India gets its results from the data service, or why it
/// does not. There is nothing to say when its files are all there.
pub fn on_service(company: &Company, beyond: &Beyond) -> Option<(Tone, String)> {
    if company.market() != Market::India {
        return None;
    }
    let of = SourceKind::Fincrux;
    if beyond.results_coming {
        return Some((Tone::Middling, format!("{of} is asked for the results")));
    }
    if let Some(service) = &company.service {
        let on = to_india_time(service.fetched_at).strftime("%d %b %Y");
        let text = format!("From {of} on {on}, not the official filings");
        return Some((Tone::Middling, text));
    }
    Some(match company.from_service {
        FromService::NotNeeded | FromService::UpToDate => return None,
        FromService::NotCovered => (
            Tone::Neutral,
            format!("{of} covers only shares on NSE, so this company needs the files"),
        ),
        _ if beyond.on_hold => (
            Tone::Neutral,
            format!("Results from {of} stay off until they are compared with reports"),
        ),
        _ if !beyond.has_key => (
            Tone::Middling,
            format!("With a free key of {of} the results come by themselves: press k"),
        ),
        FromService::Due => (Tone::Middling, format!("r fetches the results from {of}")),
        FromService::HasNone(again) => {
            let again = again.strftime("%d %b %Y");
            let text = format!("{of} has no results of this company; it is asked again on {again}");
            (Tone::Neutral, text)
        }
        FromService::UsedUp(until) => {
            let until = to_india_time(until).strftime("%H:%M on %d %b");
            let text = format!("The free requests to {of} are used up until {until}");
            (Tone::Middling, text)
        }
    })
}

pub fn points_of(assessment: &Assessment, factor: Factor) -> Option<f64> {
    let mut factors = assessment.factors.iter();
    factors.find(|f| f.factor == factor)?.points?.to_f64()
}

pub fn strengths(assessment: &Assessment) -> Vec<String> {
    remarks(assessment, |points| points >= 4, |points| 5 - points)
}

pub fn weak_points(assessment: &Assessment) -> Vec<String> {
    remarks(assessment, |points| points <= 2, |points| points)
}

/// The remarks on the scores that count, in the order that `place` gives.
fn remarks(
    assessment: &Assessment,
    counts: impl Fn(u8) -> bool,
    place: impl Fn(u8) -> u8,
) -> Vec<String> {
    let scores = assessment.factors.iter().flat_map(|factor| &factor.scores);
    let mut scores: Vec<&Score> = scores.filter(|score| counts(score.points)).collect();
    scores.sort_by_key(|score| place(score.points));
    scores.into_iter().map(remark).collect()
}

pub fn one_place(value: Decimal) -> String {
    let rounded = value.round_dp_with_strategy(1, RoundingStrategy::MidpointAwayFromZero);
    format!("{rounded:.1}")
}

pub fn signed(value: Decimal) -> String {
    let sign = if value.is_sign_negative() { "" } else { "+" };
    format!("{sign}{}%", one_place(value))
}

fn sales_of(score: &Score) -> &'static str {
    let banks = |metric| metric == Metric::InterestEarned;
    match score.figures.first() {
        Some(stored) if banks(stored.figure.metric) => "Interest earned",
        _ => "Revenue",
    }
}

/// "a year over 4 years", from the two years that were compared.
fn over(score: &Score) -> String {
    let ends = score.figures.iter().map(|f| f.figure.period.end().year());
    let years = match (ends.clone().max(), ends.min()) {
        (Some(last), Some(first)) => last - first,
        _ => 0,
    };
    match years {
        0 => "a year".to_owned(),
        1 => "in the latest year".to_owned(),
        years => format!("a year over {years} years"),
    }
}

fn remark(score: &Score) -> String {
    let value = match score.reading {
        Reading::Value(value) => value,
        Reading::Settled { because, .. } => {
            return format!("{}: {because}", score.measure.label());
        }
    };
    let is_up = !value.is_sign_negative();
    let size = one_place(value.abs());
    // A small gain among the weak points would read like praise.
    let only = if is_up && score.points <= 2 {
        "only "
    } else {
        ""
    };
    match score.measure {
        Measure::RevenueGrowth => {
            let grew = if is_up { "grew" } else { "fell" };
            format!("{} {grew} {only}{size}% {}", sales_of(score), over(score))
        }
        Measure::ProfitGrowth => {
            let grew = if is_up { "grew" } else { "fell" };
            format!("Profit {grew} {only}{size}% {}", over(score))
        }
        Measure::ReturnOnEquity => format!("Return on equity is {only}{}%", one_place(value)),
        Measure::CashBehindProfit if !is_up => {
            "More cash went out than came in over the years".to_owned()
        }
        Measure::CashBehindProfit => {
            format!("The business brought in {only}{size}% of its profit as cash")
        }
        Measure::LossYears => match value.is_zero() {
            true => format!("No loss in {} years", score.figures.len()),
            false => format!("A loss in {value} of {} years", score.figures.len()),
        },
        Measure::DebtToEquity if value.is_zero() => "No debt".to_owned(),
        Measure::DebtToEquity if size == "0.0" => "There is hardly any debt".to_owned(),
        Measure::DebtToEquity => format!("Debt is {size} times equity"),
        Measure::NetBadLoans => format!("{}% of the loans are bad", two_places(value)),
        Measure::EquityToAssets => format!("Equity is {only}{size}% of all assets"),
        Measure::LargestFall if score.points >= 4 => {
            format!("The price never fell by more than {size}%")
        }
        Measure::LargestFall => format!("The price once fell by {size}%"),
        Measure::PriceToEarnings => format!("The price is {size} times the yearly profit"),
        Measure::PriceToBook => format!("The price is {size} times the book value"),
        Measure::AboveAverage => {
            let side = if is_up { "above" } else { "below" };
            format!("The price is {size}% {side} its 200-day average")
        }
        Measure::YearReturn => {
            let rose = if is_up { "rose" } else { "fell" };
            format!("The price {rose} {only}{size}% in one year")
        }
    }
}

fn two_places(value: Decimal) -> String {
    let rounded = value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    format!("{rounded:.2}")
}

/// The values behind the points of one part of the rating.
pub fn behind(factor: &FactorScore) -> String {
    let parts: Vec<String> = factor.scores.iter().map(brief).collect();
    match (parts.is_empty(), factor.points) {
        (true, _) => "not enough data".to_owned(),
        (false, None) => format!("{}, and more is missing", parts.join(", ")),
        (false, Some(_)) => parts.join(", "),
    }
}

fn brief(score: &Score) -> String {
    let Reading::Value(value) = score.reading else {
        return match score.measure {
            Measure::PriceToEarnings => "no P/E".to_owned(),
            Measure::PriceToBook => "no P/B".to_owned(),
            Measure::ProfitGrowth if score.points > 1 => "back to a profit".to_owned(),
            Measure::ProfitGrowth => "no profit".to_owned(),
            Measure::CashBehindProfit if score.points > 1 => "cash without profit".to_owned(),
            Measure::CashBehindProfit => "no cash came in".to_owned(),
            Measure::DebtToEquity if score.points > 1 => "hardly any debt".to_owned(),
            _ => "no equity".to_owned(),
        };
    };
    let size = one_place(value);
    match score.measure {
        Measure::RevenueGrowth => match sales_of(score) {
            "Revenue" => format!("Revenue {}", signed(value)),
            _ => format!("Interest {}", signed(value)),
        },
        Measure::ProfitGrowth => format!("profit {}", signed(value)),
        Measure::ReturnOnEquity => format!("ROE {size}%"),
        Measure::CashBehindProfit => format!("cash {size}% of profit"),
        Measure::LossYears => {
            let years = score.figures.len();
            match value.to_u32() {
                Some(0) => format!("no loss in {years} years"),
                Some(1) => format!("1 loss in {years} years"),
                _ => format!("{value} losses in {years} years"),
            }
        }
        Measure::DebtToEquity => format!("debt {size}x equity"),
        Measure::NetBadLoans => format!("net NPA {}%", two_places(value)),
        Measure::EquityToAssets => format!("equity {size}% of assets"),
        Measure::LargestFall => format!("fell {size}%"),
        Measure::PriceToEarnings => format!("P/E {size}"),
        Measure::PriceToBook => format!("P/B {size}"),
        Measure::AboveAverage => {
            let side = if value.is_sign_negative() {
                "below"
            } else {
                "above"
            };
            format!("{}% {side} average", one_place(value.abs()))
        }
        Measure::YearReturn => format!("{} in a year", signed(value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(measure: Measure, value: &str, points: u8) -> Score {
        Score {
            measure,
            reading: Reading::Value(value.parse().unwrap()),
            points,
            figures: Vec::new(),
            closes: Vec::new(),
        }
    }

    fn assessment(results: u8, risk: u8, price: u8, stars: u8) -> Assessment {
        let factor = |factor, measure, points: u8| FactorScore {
            factor,
            points: Some(points.into()),
            scores: vec![score(measure, "12.34", points)],
        };
        Assessment {
            verdict: Verdict::Rated {
                stars,
                points: stars.into(),
                capped: false,
            },
            year: None,
            price_day: None,
            factors: vec![
                factor(Factor::Performance, Measure::RevenueGrowth, results),
                factor(Factor::Risk, Measure::LargestFall, risk),
                factor(Factor::Valuation, Measure::PriceToEarnings, price),
            ],
            left_out: Vec::new(),
            checks: Vec::new(),
            market_value: None,
        }
    }

    #[test]
    fn the_suggestion_follows_from_the_points() {
        let said = |results, risk, price, stars| {
            let suggestion = suggestion(&assessment(results, risk, price, stars));
            format!("{}: {}", suggestion.title, suggestion.text)
        };
        assert_eq!(
            said(5, 4, 1, 4),
            "Worth a closer look: Results are strong, but the price is high for them."
        );
        assert_eq!(
            said(3, 1, 3, 3),
            "A mixed picture: Results are fair, and the price is in the middle. The risk is high."
        );
        assert_eq!(
            said(1, 3, 1, 1),
            "Weak by these rules: Results are weak, and the price is high for them."
        );
        let mut loss = assessment(5, 5, 5, 2);
        loss.verdict = Verdict::Rated {
            stars: 2,
            points: Decimal::from(4),
            capped: true,
        };
        assert!(suggestion(&loss).text.contains("no more than 2 stars"));
    }

    #[test]
    fn nothing_tells_people_to_trade() {
        for (results, price, stars) in [(5, 5, 5), (1, 1, 1), (3, 3, 3)] {
            let found = suggestion(&assessment(results, 3, price, stars));
            let said = format!("{} {}", found.title, found.text).to_lowercase();
            for word in ["buy", "sell", "hold", "invest"] {
                assert!(!said.contains(word), "{said}");
            }
        }
    }

    #[test]
    fn good_and_bad_scores_are_told_apart() {
        let mixed = assessment(5, 2, 3, 3);
        assert_eq!(strengths(&mixed), ["Revenue grew 12.3% a year"]);
        assert_eq!(weak_points(&mixed), ["The price once fell by 12.3%"]);
    }

    #[test]
    fn a_fall_is_called_a_fall() {
        let said = |measure, value| remark(&score(measure, value, 1));
        assert_eq!(
            said(Measure::ProfitGrowth, "-7.25"),
            "Profit fell 7.3% a year"
        );
        assert_eq!(
            said(Measure::AboveAverage, "-2"),
            "The price is 2.0% below its 200-day average"
        );
        assert_eq!(
            said(Measure::YearReturn, "3"),
            "The price rose only 3.0% in one year"
        );
        assert_eq!(
            brief(&score(Measure::YearReturn, "-3", 1)),
            "-3.0% in a year"
        );
    }
}
