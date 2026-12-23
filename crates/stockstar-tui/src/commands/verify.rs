//! Compares stored figures with the ones a company published, which you read
//! from its results statement and type into a small TOML file.

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, de::Error};
use stockstar_core::{Basis, Metric, MetricKind, Period, ShareId};
use stockstar_store::Store;

use crate::Outcome;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Published {
    /// The ISIN, or US: and the symbol for a share in the United States.
    #[serde(alias = "isin", deserialize_with = "share_id")]
    share: ShareId,
    basis: Basis,
    /// The unit of the printed amounts. Per-share figures are always in full.
    unit: Unit,
    /// Where the numbers were read, so that someone else can check them.
    source: String,
    figure: Vec<PublishedFigure>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishedFigure {
    metric: Metric,
    period: Period,
    /// Text, because the number of decimals printed decides how closely the
    /// stored value must agree.
    published: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Unit {
    One,
    Lakh,
    Million,
    Crore,
}

impl Unit {
    fn size(self) -> Decimal {
        Decimal::from(match self {
            Self::One => 1,
            Self::Lakh => 100_000,
            Self::Million => 1_000_000,
            Self::Crore => 10_000_000,
        })
    }
}

fn share_id<'de, D: Deserializer<'de>>(raw: D) -> Result<ShareId, D::Error> {
    String::deserialize(raw)?.parse().map_err(D::Error::custom)
}

pub fn run(store: &Store, files: &[PathBuf], out: &mut impl Write) -> Result<Outcome> {
    let mut companies: BTreeMap<ShareId, bool> = BTreeMap::new();
    for path in files {
        let published = read(path).with_context(|| path.display().to_string())?;
        let matched = check(store, path, &published, out)?;
        *companies.entry(published.share).or_insert(true) &= matched;
    }
    let good = companies.values().filter(|matched| **matched).count();
    writeln!(
        out,
        "\n{good} of {} companies match their published results.",
        companies.len()
    )?;
    Ok(if good == companies.len() {
        Outcome::Good
    } else {
        Outcome::Problems
    })
}

fn read(path: &Path) -> Result<Published> {
    let published: Published = toml::from_str(&fs::read_to_string(path)?)?;
    ensure!(!published.figure.is_empty(), "the file lists no figures");
    ensure!(
        !published.source.trim().is_empty(),
        "say where the numbers were read in `source`"
    );
    Ok(published)
}

fn check(store: &Store, path: &Path, published: &Published, out: &mut impl Write) -> Result<bool> {
    let stored = store.figures(&published.share, published.basis, None)?;
    writeln!(
        out,
        "{}: {}, {}",
        path.display(),
        published.share,
        published.basis
    )?;
    let mut all_match = true;
    for expected in &published.figure {
        let printed = parse_printed(&expected.published)
            .with_context(|| format!("{} is not a number", expected.published))?;
        let found = stored
            .iter()
            .find(|s| s.figure.metric == expected.metric && s.figure.period == expected.period);
        let unit = match expected.metric.kind() {
            MetricKind::PerShare => Unit::One,
            _ if expected.metric == Metric::FaceValue => Unit::One,
            kind if kind.is_count() => Unit::One,
            _ => published.unit,
        };
        let verdict = match found.map(|s| s.figure.value / unit.size()) {
            None => "MISSING".to_owned(),
            Some(value) if agrees(value, printed) => "ok".to_owned(),
            Some(value) => format!("DIFFERS, stored {}", value.normalize()),
        };
        all_match &= verdict == "ok";
        writeln!(
            out,
            "  {:<36} {:<23} {:>16}  {verdict}",
            expected.metric.label(),
            expected.period,
            expected.published
        )?;
    }
    Ok(all_match)
}

/// Reads a number as statements print it: commas between digits, and brackets
/// around a loss.
fn parse_printed(raw: &str) -> Option<Decimal> {
    let raw = raw.trim();
    let bracketed = raw.strip_prefix('(').and_then(|r| r.strip_suffix(')'));
    let digits = bracketed.unwrap_or(raw).replace(',', "");
    let value = Decimal::from_str_exact(&digits)
        .ok()
        .filter(|v| v.scale() <= 10)?;
    match bracketed {
        Some(_) if value.is_sign_negative() => None,
        Some(_) => Some(-value),
        None => Some(value),
    }
}

/// True when the stored value rounds to the printed one.
fn agrees(stored: Decimal, printed: Decimal) -> bool {
    let half_of_last_digit = Decimal::new(5, printed.scale() + 1);
    let gap = stored.checked_sub(printed);
    gap.is_some_and(|gap| gap.abs() <= half_of_last_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(raw: &str) -> Decimal {
        raw.parse().unwrap()
    }

    #[test]
    fn reads_printed_numbers() {
        assert_eq!(parse_printed("3,32,861"), Some(decimal("332861")));
        assert_eq!(parse_printed("(25.05)"), Some(decimal("-25.05")));
        assert_eq!(parse_printed("-25.05"), Some(decimal("-25.05")));
        for bad in ["", "(-5)", "(5", "1.2.3", "n/a", "0.00000000001"] {
            assert_eq!(parse_printed(bad), None, "{bad}");
        }
    }

    #[test]
    fn agreement_follows_the_printed_decimals() {
        assert!(agrees(decimal("332861.4"), decimal("332861")));
        assert!(!agrees(decimal("332861.6"), decimal("332861")));
        assert!(agrees(decimal("12.345"), decimal("12.35")));
        assert!(!agrees(decimal("12.4"), decimal("12.35")));
        // The trailing zero says that two decimals were printed.
        assert!(!agrees(decimal("12.34"), decimal("12.30")));
        assert!(!agrees(Decimal::MAX, decimal("-1")));
    }
}
