//! Rates a company from 1 to 5 stars with fixed rules.
//!
//! The data has to pass the checks first, and every input has to be known.
//! When something is missing the answer is "no rating" with the reasons, never
//! a guess. Each score carries the figures and prices it was worked out from.
//!
//! The weights and steps are starting choices that still need testing on past
//! data.

mod checks;
mod facts;
mod measure;
mod rules;
#[cfg(test)]
mod tests;

pub use checks::{Check, CheckKind, CheckState};
use facts::Facts;
pub use facts::{Evidence, YEARS, since_last_jump};
use jiff::civil::Date;
pub use measure::{Measure, Reading, Unit};
pub use rules::Factor;
use rules::rulebook;
use rust_decimal::{Decimal, RoundingStrategy, prelude::ToPrimitive};

use crate::{Period, StoredFigure};

/// A company that lost money in its latest year gets no more stars than this.
const STARS_AFTER_LOSS: u8 = 2;

/// What is known about a company, and the stars if they can be given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub verdict: Verdict,
    /// The financial year that is rated.
    pub year: Option<Period>,
    /// The day of the latest price that was used.
    pub price_day: Option<Date>,
    pub factors: Vec<FactorScore>,
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Rated {
        stars: u8,
        /// The weighted points behind the stars, from 1 to 5.
        points: Decimal,
        /// Whether a loss in the latest year took stars away.
        capped: bool,
    },
    NotRated {
        reasons: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactorScore {
    pub factor: Factor,
    /// The average over the measures, or `None` when one of them is missing.
    pub points: Option<Decimal>,
    pub scores: Vec<Score>,
}

/// One measure with its points and everything it was worked out from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Score {
    pub measure: Measure,
    pub reading: Reading,
    pub points: u8,
    pub figures: Vec<StoredFigure>,
    /// The closing prices that decided the value.
    pub closes: Vec<(Date, Decimal)>,
}

pub fn assess(evidence: &Evidence) -> Assessment {
    let facts = Facts::gather(evidence);
    let mut reasons = Vec::new();
    let mut factors = Vec::new();
    for (factor, rules) in rulebook(evidence.kind) {
        let mut scores = Vec::new();
        for (measure, steps) in *rules {
            match facts.score(*measure, *steps) {
                Ok(score) => scores.push(score),
                // Several measures can lack the same figure.
                Err(reason) if reasons.contains(&reason) => {}
                Err(reason) => reasons.push(reason),
            }
        }
        let complete = scores.len() == rules.len();
        factors.push(FactorScore {
            factor: *factor,
            points: complete.then(|| average(&scores)),
            scores,
        });
    }

    let used = factors.iter().flat_map(|f| &f.scores);
    let used: Vec<&StoredFigure> = used.flat_map(|score| &score.figures).collect();
    let checks = checks::run(&facts, &used);
    for check in &checks {
        if check.state == CheckState::Failed {
            reasons.push(format!("{}: {}", check.kind.label(), check.detail));
        }
    }

    let points = weighted(&factors).filter(|_| reasons.is_empty());
    let verdict = match points {
        Some(points) => stars(points, facts.lost_money()),
        None => Verdict::NotRated { reasons },
    };
    Assessment {
        verdict,
        year: facts.years.first().copied(),
        price_day: facts.bars.last().map(|bar| bar.day),
        factors,
        checks,
    }
}

fn average(scores: &[Score]) -> Decimal {
    let sum: u32 = scores.iter().map(|score| u32::from(score.points)).sum();
    Decimal::from(sum) / Decimal::from(scores.len().max(1))
}

fn weighted(factors: &[FactorScore]) -> Option<Decimal> {
    let mut sum = Decimal::ZERO;
    for factor in factors {
        sum += factor.points? * Decimal::from(factor.factor.weight());
    }
    Some(sum / Decimal::ONE_HUNDRED)
}

fn stars(points: Decimal, lost_money: bool) -> Verdict {
    let rounded = points.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
    let earned = rounded.to_u8().unwrap_or(1).clamp(1, 5);
    let capped = lost_money && earned > STARS_AFTER_LOSS;
    Verdict::Rated {
        stars: if capped { STARS_AFTER_LOSS } else { earned },
        points,
        capped,
    }
}
