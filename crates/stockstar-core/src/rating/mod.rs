//! Rates a company from 1 to 5 stars with fixed rules.
//!
//! The data has to pass the checks first, and every input has to be known.
//! When something is missing the answer is "no rating" with the reasons, never
//! a guess. Only a few measures may be left out, and they are named. Each score
//! carries the figures and prices it was worked out from.
//!
//! The weights and steps are starting choices that still need testing on past
//! data.

mod checks;
mod facts;
mod measure;
mod rules;
mod shares;
#[cfg(test)]
mod tests;

pub use checks::{Check, CheckKind, CheckState};
use facts::Facts;
pub use facts::{Evidence, NO_PRICES, Service, UsShare, YEARS, since_last_jump};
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
    /// Measures that the filings do not state. The rating does without them.
    pub left_out: Vec<LeftOut>,
    pub checks: Vec<Check>,
    /// What all shares cost at the last close, in the currency of the prices, if
    /// the number of shares has passed its check.
    pub market_value: Option<Decimal>,
}

impl Assessment {
    /// How many measures count, and how many there are for such a company.
    pub fn measures(&self) -> (usize, usize) {
        let used = self.factors.iter().map(|factor| factor.scores.len()).sum();
        (used, used + self.left_out.len())
    }
}

/// A measure that a rating does without.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub factor: Factor,
    pub measure: Measure,
    pub because: String,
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
    /// The average over the measures, or `None` when a needed one is missing.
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
    let mut left_out = Vec::new();
    let rules = match rulebook(evidence.kind) {
        Ok(rules) => &rules[..],
        Err(reason) => {
            reasons.push(reason.to_owned());
            &[]
        }
    };
    for (factor, rules) in rules {
        let mut scores = Vec::new();
        let mut complete = true;
        for (measure, steps) in *rules {
            match facts.score(*measure, *steps) {
                Ok(score) => scores.push(score),
                Err(because) if facts.may_lack(*measure) => left_out.push(LeftOut {
                    factor: *factor,
                    measure: *measure,
                    because,
                }),
                Err(reason) => {
                    complete = false;
                    // Several measures can lack the same figure.
                    if !reasons.contains(&reason) {
                        reasons.push(reason);
                    }
                }
            }
        }
        factors.push(FactorScore {
            factor: *factor,
            points: complete.then(|| average(&scores)),
            scores,
        });
    }

    // What stops the rating already is not named a second time.
    left_out.retain(|left: &LeftOut| !reasons.contains(&left.because));

    let used = factors.iter().flat_map(|f| &f.scores);
    let used: Vec<&StoredFigure> = used.flat_map(|score| &score.figures).collect();
    let checks = checks::run(&facts, &used);
    for check in checks.iter().filter(|_| !factors.is_empty()) {
        let is_named = reasons.iter().any(|reason| check.detail.contains(reason));
        if check.state == CheckState::Failed && !is_named {
            reasons.push(format!("{}: {}", check.kind.label(), check.detail));
        }
    }

    let points = weighted(&factors).filter(|_| reasons.is_empty());
    let verdict = match points {
        Some(points) => stars(points, facts.lost_money()),
        None => Verdict::NotRated { reasons },
    };
    let shares_fit = checks
        .iter()
        .any(|check| check.kind == CheckKind::Shares && check.state == CheckState::Passed);
    let market_value = facts
        .last_bar()
        .and_then(|last| facts.value_at(last.close))
        .ok()
        .filter(|_| shares_fit);
    Assessment {
        verdict,
        year: facts.years.first().copied(),
        price_day: facts.bars.last().map(|bar| bar.day),
        factors,
        left_out,
        checks,
        market_value: market_value.map(|amount| amount.value),
    }
}

/// The end of the latest year, if results of enough years in a row are there for
/// a rating.
pub fn latest_year(evidence: &Evidence) -> Option<Date> {
    let year = Facts::gather(evidence).latest_year().ok()?;
    Some(year.end())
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
