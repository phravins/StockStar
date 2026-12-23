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

use super::{
    debt,
    tags::{COVER, COVER_TAGS, Form, INSURANCE_REVENUE, TAXONOMIES, form, tags},
};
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
    form_name: String,
    filed: Date,
    by_standard: BTreeMap<&'static str, Vec<Candidate>>,
    /// The numbers on the cover page, which belong to no standard.
    cover: Vec<Candidate>,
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
                let tag = Tag {
                    metric,
                    standard: Some(standard),
                    rank,
                    name: format!("{taxonomy}:{name}"),
                };
                add_all(&mut filings, &tag, raw)?;
            }
        }
    }
    for (metric, name) in COVER_TAGS {
        let raw = company.facts.get(COVER).and_then(|tags| tags.get(name));
        if let Some(raw) = raw {
            let tag = Tag {
                metric,
                standard: None,
                rank: 0,
                name: format!("{COVER}:{name}"),
            };
            add_all(&mut filings, &tag, raw)?;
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

/// A tag, and which figure it stands for.
struct Tag {
    metric: Metric,
    /// The standard that the tag belongs to, or none for the cover page.
    standard: Option<AccountingStandard>,
    rank: usize,
    name: String,
}

fn add_all(
    filings: &mut BTreeMap<String, Filing>,
    tag: &Tag,
    raw: &RawValue,
) -> Result<(), String> {
    let concept: Concept =
        serde_json::from_str(raw.get()).map_err(|e| format!("{}, {}", tag.name, json_place(&e)))?;
    for (unit, facts) in concept.units {
        let Some(currency) = currency_of(tag.metric, &unit) else {
            continue;
        };
        for fact in facts {
            add(filings, tag, currency, &fact)?;
        }
    }
    Ok(())
}

/// Amounts are in a unit such as `USD`, amounts per share in `USD/shares`, and
/// numbers of shares in `shares`.
fn currency_of(metric: Metric, unit: &str) -> Option<Currency> {
    let code = match metric.kind() {
        kind if kind.is_count() => return (unit == "shares").then_some(Currency::NONE),
        MetricKind::PerShare => unit.strip_suffix("/shares")?,
        _ => unit,
    };
    code.parse().ok()
}

fn add(
    filings: &mut BTreeMap<String, Filing>,
    from: &Tag,
    currency: Currency,
    fact: &Fact,
) -> Result<(), String> {
    let (metric, tag) = (from.metric, &from.name);
    let (Some(form), Some(value)) = (form(fact.form), fact.val) else {
        return Ok(());
    };
    let day = |raw: &str| parse_date(raw).ok_or_else(|| format!("{tag} has a date that is none"));
    let (filed, end) = (day(fact.filed)?, day(fact.end)?);
    let period = match (metric.kind(), fact.start) {
        (MetricKind::Flow | MetricKind::PerShare | MetricKind::AverageCount, Some(start)) => {
            Period::duration(day(start)?, end).map_err(|e| format!("{tag}: {e}"))?
        }
        (MetricKind::Balance | MetricKind::EndOfPeriod | MetricKind::Count, None) => {
            Period::Instant(end)
        }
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
        form_name: fact.form.to_owned(),
        filed,
        by_standard: BTreeMap::new(),
        cover: Vec::new(),
    });
    let candidates = match from.standard {
        Some(standard) => filing.by_standard.entry(standard.code()).or_default(),
        None => &mut filing.cover,
    };
    candidates.push(Candidate {
        metric,
        period,
        currency,
        value: value.normalize(),
        rank: from.rank,
        tag: tag.clone(),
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
    let is_ours = |c: &Candidate| c.currency == currency || c.currency == Currency::NONE;
    let candidates = candidates.into_iter().filter(is_ours);
    let (figures, held) = choose(filing.cover.into_iter().chain(candidates));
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
        form: Some(filing.form_name),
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
    let amounts = candidates
        .iter()
        .filter(|candidate| candidate.currency != Currency::NONE);
    for candidate in amounts {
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
    let mut debts: BTreeMap<Period, Vec<Candidate>> = BTreeMap::new();
    for candidate in candidates {
        if candidate.metric == Metric::Borrowings && candidate.tag.starts_with(US_GAAP) {
            debts.entry(candidate.period).or_default().push(candidate);
            continue;
        }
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
        if values.len() > 1 && !are_rounded(metric, &values) {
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
    figures.extend(
        debts
            .iter()
            .filter_map(|(day, parts)| all_debt(*day, parts)),
    );
    add_owners(&mut figures, &held);
    leave_out_lone_totals(&mut figures);
    hold_unbalanced(&mut figures, &mut held);
    (figures, held)
}

/// The start of a tag of the American standard.
const US_GAAP: &str = "us-gaap:";

fn all_debt(day: Period, parts: &[Candidate]) -> Option<Figure> {
    let value = |name: &str| {
        let of_tag = parts
            .iter()
            .filter(|part| part.tag[US_GAAP.len()..] == *name);
        let mut values = of_tag.map(|part| part.value);
        let first = values.next()?;
        values.all(|other| other == first).then_some(first)
    };
    let (sum, tag) = debt::total(value)?;
    Some(Figure {
        metric: Metric::Borrowings,
        period: day,
        value: sum,
        currency: parts.first()?.currency,
        tag,
    })
}

/// The cover page counts single shares, and the balance sheet often thousands or
/// millions of them.
fn are_rounded(metric: Metric, values: &BTreeSet<Decimal>) -> bool {
    let (Some(least), Some(most)) = (values.first(), values.last()) else {
        return false;
    };
    metric == Metric::SharesOutstanding
        && *least > Decimal::ZERO
        && (most - least) * Decimal::ONE_HUNDRED <= *least
}

/// What belongs to the company's own shareholders, for filings that state only
/// the total and the part of minority holders.
fn add_owners(figures: &mut Vec<Figure>, held: &[HeldFact]) {
    for (owners, total, minority) in [
        (
            Metric::NetProfitOwners,
            Metric::NetProfit,
            Metric::NetProfitMinority,
        ),
        (
            Metric::EquityOwners,
            Metric::TotalEquity,
            Metric::EquityMinority,
        ),
    ] {
        // Two values that contradict each other are not replaced by a third.
        if held.iter().any(|held| held.metric == owners) {
            continue;
        }
        let of = |metric: Metric| -> BTreeMap<Period, &Figure> {
            let figures = figures.iter().filter(|figure| figure.metric == metric);
            figures.map(|figure| (figure.period, figure)).collect()
        };
        let (stated, minority) = (of(owners), of(minority));
        let missing = of(total)
            .into_iter()
            .filter(|(period, _)| !stated.contains_key(period));
        let found: Vec<Figure> = missing
            .filter_map(|(period, total)| {
                let theirs = minority.get(&period)?;
                let name = theirs.tag.rsplit(':').next()?;
                Some(Figure {
                    metric: owners,
                    period,
                    value: total.value.checked_sub(theirs.value)?,
                    currency: total.currency,
                    tag: format!("{} - {name}", total.tag),
                })
            })
            .collect();
        figures.extend(found);
    }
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
