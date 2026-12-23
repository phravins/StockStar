//! Reads all results of a company from the one file that the SEC makes of its
//! filings.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use jiff::{Timestamp, civil::Date};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::value::RawValue;
use stockstar_core::{
    AccountingStandard, Basis, Currency, DateOrigin, EntityKind, Figure, FilingDate, FilingRecord,
    HeldFact, IsinOrigin, Metric, MetricKind, Period, PeriodLength, ShareId, SourceKind,
    SourceRecord, clean_text, parse_date,
};

use super::tags::{Form, INSURANCE_REVENUE, TAXONOMIES, form, tags};
use crate::{http::json_place, local_file::sha256_hex};

#[derive(Deserialize)]
struct Company<'a> {
    #[serde(borrow, default)]
    facts: BTreeMap<String, BTreeMap<String, &'a RawValue>>,
}

#[derive(Deserialize)]
struct Concept<'a> {
    #[serde(borrow)]
    units: BTreeMap<String, Vec<Fact<'a>>>,
}

/// One value with the filing it stands in. Values stay as text, so they never
/// pass through a floating point number.
#[derive(Deserialize)]
struct Fact<'a> {
    start: Option<&'a str>,
    end: &'a str,
    #[serde(borrow)]
    val: Option<&'a RawValue>,
    accn: &'a str,
    form: &'a str,
    filed: &'a str,
}

/// Who the filings belong to.
pub(super) struct Owner<'a> {
    pub share: &'a ShareId,
    pub symbol: &'a str,
    pub name: &'a str,
    pub kind: EntityKind,
}

/// One value that fits its figure.
struct Candidate {
    metric: Metric,
    period: Period,
    currency: Currency,
    value: Decimal,
    /// The place of the tag among the ones of the figure; the first one counts.
    rank: usize,
    tag: String,
}

struct Filing {
    form: Form,
    filed: Date,
    by_standard: BTreeMap<&'static str, Vec<Candidate>>,
}

/// Gives one record for each filing with results.
pub(super) fn read(
    file_name: &str,
    bytes: &[u8],
    owner: &Owner,
    fetched_at: Timestamp,
) -> Result<Vec<FilingRecord>, String> {
    let company: Company = serde_json::from_slice(bytes).map_err(|e| json_place(&e))?;
    let mut filings: BTreeMap<String, Filing> = BTreeMap::new();
    for (taxonomy, standard) in TAXONOMIES {
        let Some(concepts) = company.facts.get(taxonomy) else {
            continue;
        };
        for (metric, names) in tags(standard, owner.kind) {
            for (rank, name) in names.iter().enumerate() {
                let Some(raw) = concepts.get(*name) else {
                    continue;
                };
                let concept: Concept = serde_json::from_str(raw.get())
                    .map_err(|e| format!("{name}, {}", json_place(&e)))?;
                for (unit, facts) in concept.units {
                    let Some(currency) = currency_of(metric, &unit) else {
                        continue;
                    };
                    for fact in facts {
                        let tag = format!("{taxonomy}:{name}");
                        add(&mut filings, standard, metric, currency, rank, tag, &fact)?;
                    }
                }
            }
        }
    }
    let source = SourceRecord {
        kind: SourceKind::SecEdgar,
        file_name: file_name.to_owned(),
        sha256: sha256_hex(bytes),
        byte_len: bytes.len() as u64,
        fetched_at,
    };
    let records = filings.into_iter();
    Ok(records
        .filter_map(|(accession, filing)| record(accession, filing, owner, &source))
        .collect())
}

/// Amounts are in a unit such as `USD`, and amounts per share in `USD/shares`.
fn currency_of(metric: Metric, unit: &str) -> Option<Currency> {
    let code = match metric.kind() {
        MetricKind::PerShare => unit.strip_suffix("/shares")?,
        _ => unit,
    };
    code.parse().ok()
}

fn add(
    filings: &mut BTreeMap<String, Filing>,
    standard: AccountingStandard,
    metric: Metric,
    currency: Currency,
    rank: usize,
    tag: String,
    fact: &Fact,
) -> Result<(), String> {
    let (Some(form), Some(value)) = (form(fact.form), fact.val) else {
        return Ok(());
    };
    let day = |raw: &str| parse_date(raw).ok_or_else(|| format!("{tag} has a date that is none"));
    let (filed, end) = (day(fact.filed)?, day(fact.end)?);
    let period = match (metric.kind(), fact.start) {
        (MetricKind::Flow | MetricKind::PerShare, Some(start)) => {
            Period::duration(day(start)?, end).map_err(|e| format!("{tag}: {e}"))?
        }
        (MetricKind::Balance | MetricKind::EndOfPeriod, None) => Period::Instant(end),
        _ => return Ok(()),
    };
    // One month, or everything since the company began, is not a result that
    // can be put next to others. A period that ends after the day of the filing
    // is a forecast or a slip.
    if period.length() == Some(PeriodLength::Other) || end > filed {
        return Ok(());
    }
    let is_number = |b: u8| b.is_ascii_digit() || b == b'-';
    if fact.accn.is_empty() || fact.accn.len() > 25 || !fact.accn.bytes().all(is_number) {
        return Err(format!("{tag} has a filing number that is none"));
    }
    let raw = value.get();
    let value = Decimal::from_str_exact(raw)
        .or_else(|_| Decimal::from_scientific(raw))
        .map_err(|_| format!("{tag} has a value that is not a number"))?;
    let filing = filings.entry(fact.accn.to_owned()).or_insert(Filing {
        form,
        filed,
        by_standard: BTreeMap::new(),
    });
    let candidates = filing.by_standard.entry(standard.code()).or_default();
    candidates.push(Candidate {
        metric,
        period,
        currency,
        value: value.normalize(),
        rank,
        tag,
    });
    Ok(())
}

fn record(
    accession: String,
    filing: Filing,
    owner: &Owner,
    source: &SourceRecord,
) -> Option<FilingRecord> {
    // A filing uses one standard; a few values of another one can be repeated.
    let (standard, candidates) = filing
        .by_standard
        .into_iter()
        .max_by_key(|(_, candidates)| candidates.len())?;
    let standard: AccountingStandard = standard.parse().ok()?;
    let currency = own_currency(&candidates)?;
    let candidates = candidates.into_iter().filter(|c| c.currency == currency);
    let (figures, held) = choose(candidates);
    let period = main_period(&figures, filing.form)?;
    Some(FilingRecord {
        share: owner.share.clone(),
        isin_origin: IsinOrigin::Registrant,
        company_name: clean_text(owner.name),
        symbol: Some(owner.symbol.to_owned()),
        entity_kind: owner.kind,
        basis: Basis::Consolidated,
        standard,
        audited: filing.form.audited,
        period,
        filed: FilingDate {
            date: filing.filed,
            time: None,
            origin: DateOrigin::Source,
        },
        accession: Some(accession),
        source: source.clone(),
        figures,
        held,
    })
}

/// The currency in which the company keeps its books. Companies from other
/// countries often repeat the latest year in dollars for convenience, so the
/// currency with the most values is theirs.
fn own_currency(candidates: &[Candidate]) -> Option<Currency> {
    let mut counts: BTreeMap<&str, (usize, Currency)> = BTreeMap::new();
    for candidate in candidates {
        let slot = counts.entry(candidate.currency.as_str());
        slot.or_insert((0, candidate.currency)).0 += 1;
    }
    let most = counts
        .into_values()
        .max_by_key(|(count, currency)| (*count, *currency != Currency::USD));
    most.map(|(_, currency)| currency)
}

/// Takes one value for each figure and period. When the tag that counts has two
/// different values, neither can be trusted over the other.
fn choose(candidates: impl Iterator<Item = Candidate>) -> (Vec<Figure>, Vec<HeldFact>) {
    let mut best: BTreeMap<(Metric, Period), Vec<Candidate>> = BTreeMap::new();
    let mut largest_sales: BTreeMap<Period, Decimal> = BTreeMap::new();
    for candidate in candidates {
        // Sales with the tax on them can be larger than the revenue.
        if candidate.metric == Metric::Revenue && !candidate.tag.contains("IncludingAssessedTax") {
            let largest = largest_sales.entry(candidate.period);
            let largest = largest.or_insert(candidate.value);
            *largest = candidate.value.max(*largest);
        }
        match best.entry((candidate.metric, candidate.period)) {
            Entry::Vacant(slot) => {
                slot.insert(vec![candidate]);
            }
            Entry::Occupied(mut slot) => {
                let rank = slot.get()[0].rank;
                if candidate.rank < rank {
                    slot.insert(vec![candidate]);
                } else if candidate.rank == rank {
                    slot.get_mut().push(candidate);
                }
            }
        }
    }
    let mut figures = Vec::new();
    let mut held = Vec::new();
    for ((metric, period), candidates) in best {
        let values: BTreeSet<Decimal> = candidates.iter().map(|c| c.value).collect();
        let first = &candidates[0];
        if values.len() > 1 {
            let values: Vec<_> = values.iter().map(Decimal::to_string).collect();
            held.push(HeldFact {
                metric,
                tag: first.tag.clone(),
                reason: format!("the filing gives {} for {period}", values.join(" and ")),
            });
            continue;
        }
        if metric == Metric::Revenue {
            if first.tag.ends_with(INSURANCE_REVENUE) {
                continue;
            }
            // Some filings tag the sales of one business or country as the
            // total. Losses that count as revenue explain a small difference.
            let largest = largest_sales.get(&period).copied().unwrap_or_default();
            if first.value * Decimal::from(10) < largest * Decimal::from(9) {
                held.push(HeldFact {
                    metric,
                    tag: first.tag.clone(),
                    reason: format!(
                        "the total of {} for {period} is less than its part of {largest}",
                        first.value
                    ),
                });
                continue;
            }
        }
        figures.push(Figure {
            metric,
            period,
            value: first.value,
            currency: first.currency,
            tag: first.tag.clone(),
        });
    }
    leave_out_lone_totals(&mut figures);
    hold_unbalanced(&mut figures, &mut held);
    (figures, held)
}

/// Notes often repeat the total assets of an earlier day in a changed form and
/// without the rest of that balance sheet. The filing with all of it counts.
fn leave_out_lone_totals(figures: &mut Vec<Figure>) {
    let sums = figures
        .iter()
        .filter(|figure| figure.metric == Metric::EquityAndLiabilities);
    let whole: BTreeSet<Period> = sums.map(|figure| figure.period).collect();
    if !whole.is_empty() {
        figures.retain(|figure| {
            figure.metric != Metric::TotalAssets || whole.contains(&figure.period)
        });
    }
}

/// Both sides of a balance sheet have the same sum. If they do not, one of the
/// two is wrong, and nothing shows which.
fn hold_unbalanced(figures: &mut Vec<Figure>, held: &mut Vec<HeldFact>) {
    let sum = |metric: Metric| -> BTreeMap<Period, Decimal> {
        let figures = figures.iter().filter(|figure| figure.metric == metric);
        figures.map(|f| (f.period, f.value)).collect()
    };
    let (assets, other) = (sum(Metric::TotalAssets), sum(Metric::EquityAndLiabilities));
    let differs = |period: &Period| {
        let two = assets.get(period).zip(other.get(period));
        two.filter(|(a, b)| a != b)
    };
    figures.retain(|figure| {
        let is_sum = matches!(
            figure.metric,
            Metric::TotalAssets | Metric::EquityAndLiabilities
        );
        let Some((assets, other)) = differs(&figure.period).filter(|_| is_sum) else {
            return true;
        };
        held.push(HeldFact {
            metric: figure.metric,
            tag: figure.tag.clone(),
            reason: format!(
                "the two sides of the balance sheet on {} differ: {assets} and {other}",
                figure.period
            ),
        });
        false
    });
}

/// The period that the filing reports on: the one that ends last, and of those
/// the year in a yearly report and the quarter in the others.
fn main_period(figures: &[Figure], form: Form) -> Option<Period> {
    let periods = figures.iter().map(|figure| figure.period);
    let days = |period: &Period| {
        let start = period.start().unwrap_or(period.end());
        (period.end() - start).get_days()
    };
    let flows = periods.clone().filter(|period| period.start().is_some());
    let main = flows.max_by_key(|period| {
        let length = days(period);
        (period.end(), if form.yearly { length } else { -length })
    });
    main.or_else(|| periods.max_by_key(Period::end))
}

#[cfg(test)]
mod tests;
