use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use chrono::{DateTime, Days, NaiveDate, Utc};
use rust_decimal::Decimal;
use stockstar_core::{
    Basis, Currency, DateOrigin, Figure, FilingDate, FilingRecord, HeldFact, Isin, IsinError,
    IsinOrigin, Metric, MetricKind, Period, SourceKind, SourceRecord, clean_text,
};
use thiserror::Error;

use super::{
    file_name::upload_time,
    tags::{ResultsForm, is_results_namespace, metric_for},
};
use crate::{
    LocalFile,
    xbrl::{Fact, Instance, Unit, XbrlError},
};

/// What a results file says, before it is tied to a company in the store.
#[derive(Debug, Clone)]
pub struct ResultsFile {
    pub form: ResultsForm,
    pub isin: Option<Isin>,
    pub company_name: String,
    pub symbol: Option<String>,
    pub basis: Basis,
    pub audited: Option<bool>,
    pub period: Period,
    /// The filing date and time in the file name, when there is one.
    pub uploaded: Option<FilingDate>,
    /// The rounding the company used in its printed statement. Values in the
    /// file are already in full rupees, so this is never used to scale them.
    pub rounding: Option<String>,
    pub figures: Vec<Figure>,
    /// Facts that could not be used safely, with the reason.
    pub held: Vec<HeldFact>,
    /// Company-wide numbers that StockStar has no use for yet.
    pub unmapped: Vec<UnmappedFact>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmappedFact {
    pub tag: String,
    pub period: Option<Period>,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ImportError {
    #[error(transparent)]
    Xbrl(#[from] XbrlError),
    #[error("the file has no Indian financial results tags{}", list_found(.0))]
    NotResults(Vec<String>),
    #[error("insurance results are not supported yet")]
    Insurer,
    #[error("the layout is unclear: {0}. Give it with --form if you are sure")]
    FormUnclear(String),
    #[error("the file does not say whether it is standalone or consolidated")]
    BasisMissing,
    #[error("the file gives more than one {what}: {values}")]
    Contradiction { what: &'static str, values: String },
    #[error("the ISIN in the file, {value}, is not valid: {error}")]
    BadIsin { value: String, error: IsinError },
    #[error("the file does not give the dates of its reporting period")]
    PeriodMissing,
    #[error("no figure in the file could be used")]
    NoFigures,
    #[error("the file does not state an ISIN. Give it with --isin")]
    IsinMissing,
    #[error("the file belongs to {in_file}, not to {given}")]
    IsinMismatch { in_file: Isin, given: Isin },
    #[error("the file name does not show the filing date. Give it with --filed")]
    FilingDateMissing,
    #[error("the filing date {filed} is not after the period it reports on, which ends {end}")]
    FiledTooEarly { filed: NaiveDate, end: NaiveDate },
    #[error("the filing date {0} is in the future")]
    FiledInFuture(NaiveDate),
}

fn list_found(namespaces: &[String]) -> String {
    if namespaces.is_empty() {
        return String::new();
    }
    format!("; it uses {}", namespaces.join(", "))
}

impl ResultsFile {
    /// Reads a results file. `form` overrides the detected layout.
    pub fn parse(file: &LocalFile, form: Option<ResultsForm>) -> Result<Self, ImportError> {
        let instance = Instance::parse(&file.bytes)?;
        let facts = CompanyFacts::select(&instance)?;
        let mut warnings = Vec::new();
        if instance.unread_elements > 0 {
            let count = instance.unread_elements;
            warnings.push(format!("{count} grouped or unknown elements were not read"));
        }

        let form = match form {
            Some(form) => form,
            None => detect_form(&instance, &facts, &file.name, &mut warnings)?,
        };
        let (basis, period) = read_basis(&facts)?;
        check_reporting_dates(&facts, period, &mut warnings);
        let isin = match facts.only_text("ISIN", "ISIN")? {
            Some(value) => Some(
                value
                    .parse()
                    .map_err(|error| ImportError::BadIsin { value, error })?,
            ),
            None => None,
        };
        let symbol = facts.first_text("Symbol").and_then(|s| exchange_symbol(&s));
        let company_name = facts
            .first_text("NameOfTheCompany")
            .or_else(|| facts.first_text("NameOfCompany"))
            .or_else(|| symbol.clone())
            .unwrap_or_else(|| "Unnamed company".to_owned());

        let mut reader = FigureReader::default();
        for fact in &facts.facts {
            reader.add(&instance, fact, form);
        }
        if reader.figures.is_empty() {
            return Err(ImportError::NoFigures);
        }
        Ok(Self {
            form,
            isin,
            company_name,
            symbol,
            basis,
            audited: facts
                .first_text("WhetherResultsAreAuditedOrUnaudited")
                .and_then(|s| read_audited(&s)),
            period,
            uploaded: upload_time(&file.name).map(|(date, time)| FilingDate {
                date,
                time: Some(time),
                origin: DateOrigin::FileName,
            }),
            rounding: facts
                .first_text("LevelOfRounding")
                .or_else(|| facts.first_text("LevelOfRoundingUsedInFinancialStatements")),
            figures: reader.figures.into_values().collect(),
            held: reader.held,
            unmapped: reader.unmapped,
            warnings,
        })
    }

    /// Ties the file to a company and a filing date, which are taken from the
    /// file where it has them and from the user otherwise.
    pub fn into_record(
        self,
        file: &LocalFile,
        isin: Option<Isin>,
        filed: Option<NaiveDate>,
        fetched_at: DateTime<Utc>,
    ) -> Result<FilingRecord, ImportError> {
        let (isin, isin_origin) = match (self.isin, isin) {
            (Some(in_file), Some(given)) if in_file != given => {
                return Err(ImportError::IsinMismatch { in_file, given });
            }
            (Some(in_file), _) => (in_file, IsinOrigin::Filing),
            (None, Some(given)) => (given, IsinOrigin::User),
            (None, None) => return Err(ImportError::IsinMissing),
        };
        let filed = match (filed, self.uploaded) {
            // Keeps the time of day when the user confirms the same date.
            (Some(date), Some(uploaded)) if date == uploaded.date => uploaded,
            (Some(date), _) => FilingDate {
                date,
                time: None,
                origin: DateOrigin::User,
            },
            (None, Some(uploaded)) => uploaded,
            (None, None) => return Err(ImportError::FilingDateMissing),
        };
        let end = self.period.end();
        if filed.date <= end {
            return Err(ImportError::FiledTooEarly {
                filed: filed.date,
                end,
            });
        }
        // India is ahead of UTC, so its date can be one day later.
        if filed.date > fetched_at.date_naive() + Days::new(1) {
            return Err(ImportError::FiledInFuture(filed.date));
        }
        Ok(FilingRecord {
            isin,
            isin_origin,
            company_name: self.company_name,
            symbol: self.symbol,
            entity_kind: self.form.entity_kind(),
            basis: self.basis,
            standard: self.form.standard(),
            audited: self.audited,
            period: self.period,
            filed,
            source: SourceRecord {
                kind: SourceKind::NseFiling,
                file_name: file.name.clone(),
                sha256: file.sha256.clone(),
                byte_len: file.bytes.len() as u64,
                fetched_at,
            },
            figures: self.figures,
            held: self.held,
        })
    }
}

/// The facts about the whole company. Facts about one segment, one related
/// party and so on carry a dimension and are left out.
struct CompanyFacts<'a> {
    instance: &'a Instance,
    facts: Vec<&'a Fact>,
}

impl<'a> CompanyFacts<'a> {
    fn select(instance: &'a Instance) -> Result<Self, ImportError> {
        let is_result = |f: &&Fact| is_results_namespace(&f.namespace);
        if !instance.facts.iter().any(|f| is_result(&f)) {
            let found: BTreeSet<_> = instance.facts.iter().map(|f| &*f.namespace).collect();
            let found = found.into_iter().take(5).map(clean_text).collect();
            return Err(ImportError::NotResults(found));
        }
        let facts = instance
            .facts
            .iter()
            .filter(is_result)
            .filter(|f| !instance.context(f).is_some_and(|c| c.has_dimensions))
            .collect();
        Ok(Self { instance, facts })
    }

    fn has(&self, tag: &str) -> bool {
        self.facts
            .iter()
            .any(|f| f.name == tag && f.value.is_some())
    }

    fn texts(&self, tag: &str) -> impl Iterator<Item = (&'a Fact, String)> {
        let matching = self.facts.iter().filter(move |f| f.name == tag);
        matching.filter_map(|f| {
            let text = clean_text(f.value.as_deref()?);
            (!text.is_empty()).then_some((*f, text))
        })
    }

    fn first_text(&self, tag: &str) -> Option<String> {
        self.texts(tag).next().map(|(_, text)| text)
    }

    /// Like `first_text`, but refuses a file that contradicts itself.
    fn only_text(&self, tag: &str, what: &'static str) -> Result<Option<String>, ImportError> {
        let mut values: BTreeSet<_> = self.texts(tag).map(|(_, text)| text).collect();
        let first = values.pop_first();
        match (&first, values.is_empty()) {
            (Some(first), false) => {
                let rest = values.into_iter().take(4);
                let values = std::iter::once(first.clone())
                    .chain(rest)
                    .collect::<Vec<_>>();
                Err(ImportError::Contradiction {
                    what,
                    values: values.join(", "),
                })
            }
            _ => Ok(first),
        }
    }
}

fn read_basis(facts: &CompanyFacts) -> Result<(Basis, Period), ImportError> {
    const TAG: &str = "NatureOfReportStandaloneConsolidated";
    let value = facts
        .only_text(TAG, "basis")?
        .ok_or(ImportError::BasisMissing)?;
    let basis = match value.to_ascii_lowercase().as_str() {
        "standalone" => Basis::Standalone,
        "consolidated" => Basis::Consolidated,
        _ => return Err(ImportError::BasisMissing),
    };
    // The general information sits in the context of the reporting period.
    let periods: BTreeSet<_> = facts
        .texts(TAG)
        .filter_map(|(fact, _)| facts.instance.context(fact)?.period)
        .filter(|period| period.start().is_some())
        .collect();
    let mut periods = periods.into_iter();
    match (periods.next(), periods.next()) {
        (Some(period), None) => Ok((basis, period)),
        (Some(a), Some(b)) => Err(ImportError::Contradiction {
            what: "reporting period",
            values: format!("{a}, {b}"),
        }),
        (None, _) => Err(ImportError::PeriodMissing),
    }
}

fn check_reporting_dates(facts: &CompanyFacts, period: Period, warnings: &mut Vec<String>) {
    let stated = [
        ("DateOfStartOfReportingPeriod", period.start()),
        ("DateOfEndOfReportingPeriod", Some(period.end())),
    ];
    for (tag, expected) in stated {
        let date = facts
            .first_text(tag)
            .and_then(|s| s.parse::<NaiveDate>().ok());
        if let (Some(date), Some(expected)) = (date, expected)
            && date != expected
        {
            warnings.push(format!(
                "{tag} is {date}, but the figures are dated {expected}"
            ));
        }
    }
}

/// Settles the layout from the names in the file and from its tags. When the
/// two disagree the import stops, because a wrong layout gives wrong figures.
fn detect_form(
    instance: &Instance,
    facts: &CompanyFacts,
    file_name: &str,
    warnings: &mut Vec<String>,
) -> Result<ResultsForm, ImportError> {
    use ResultsForm::*;

    let names = instance
        .schema_refs
        .iter()
        .map(String::as_str)
        .chain([file_name]);
    let names = names
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase()
        .replace('-', "_");
    let insurer_tags = [
        "ProfitLossAfterTaxAndExtraordinaryItems",
        "ProfitLossAfterTax",
    ];
    if names.contains("INSURANCE") || insurer_tags.iter().any(|tag| facts.has(tag)) {
        return Err(ImportError::Insurer);
    }

    let from_name = if names.contains("NBFC") {
        Some(NbfcIndAs)
    } else if names.contains("NONINDAS") || names.contains("NON_INDAS") {
        Some(NonIndAs)
    } else if names.contains("BANKING") {
        Some(Banking)
    } else if names.contains("INDAS") {
        Some(IndAs)
    } else {
        None
    };
    let from_tags = if facts.has("InterestEarned") {
        Some(Banking)
    } else if facts.has("ProfitLossForThePeriod") || facts.has("ShareholdersFunds") {
        Some(NonIndAs)
    } else if facts.has("ProfitLossForPeriod") {
        Some(IndAs)
    } else {
        None
    };
    match (from_name, from_tags) {
        (Some(name), Some(tags)) if name == tags => Ok(name),
        // The two Ind AS layouts share their main tags.
        (Some(NbfcIndAs), Some(IndAs)) => Ok(NbfcIndAs),
        (Some(name), None) => Ok(name),
        (Some(name), Some(tags)) => Err(ImportError::FormUnclear(format!(
            "its name says {name} but its tags say {tags}"
        ))),
        (None, Some(IndAs)) => {
            warnings.push(
                "read as an ordinary company; if it is an NBFC, import it again with --form nbfc"
                    .to_owned(),
            );
            Ok(IndAs)
        }
        (None, Some(tags)) => Ok(tags),
        (None, None) => Err(ImportError::FormUnclear(
            "it has no net profit tag".to_owned(),
        )),
    }
}

fn exchange_symbol(raw: &str) -> Option<String> {
    let symbol = raw.to_ascii_uppercase();
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '&' || c == '-';
    let placeholder = matches!(symbol.as_str(), "NOTLISTED" | "NA" | "-");
    (!placeholder && symbol.len() <= 20 && symbol.chars().all(allowed)).then_some(symbol)
}

fn read_audited(raw: &str) -> Option<bool> {
    let letters: String = raw.chars().filter(char::is_ascii_alphabetic).collect();
    match letters.to_ascii_lowercase().as_str() {
        "audited" => Some(true),
        "unaudited" => Some(false),
        _ => None,
    }
}

#[derive(Default)]
struct FigureReader {
    figures: BTreeMap<(Metric, Period), Figure>,
    /// Metrics and periods for which the file gives different values.
    disputed: BTreeSet<(Metric, Period)>,
    held: Vec<HeldFact>,
    unmapped: Vec<UnmappedFact>,
}

impl FigureReader {
    fn add(&mut self, instance: &Instance, fact: &Fact, form: ResultsForm) {
        // An absent value is missing, which is not the same as zero.
        let Some(raw) = &fact.value else { return };
        let period = instance.context(fact).and_then(|c| c.period);
        let Some(metric) = metric_for(&fact.name, form) else {
            if fact.unit_id.is_some() {
                self.unmapped.push(UnmappedFact {
                    tag: clean_text(&fact.name),
                    period,
                    value: clean_text(raw),
                });
            }
            return;
        };
        let checked = usable_period(metric, period)
            .and_then(|period| Ok((period, usable_currency(metric, instance.unit(fact))?)))
            .and_then(|(period, currency)| {
                let value = Decimal::from_str_exact(raw)
                    .map_err(|_| format!("{} is not a plain number", clean_text(raw)))?;
                Ok((period, currency, value.normalize()))
            });
        let (period, currency, value) = match checked {
            Ok(parts) => parts,
            Err(reason) => return self.hold(metric, fact, reason),
        };

        let key = (metric, period);
        if self.disputed.contains(&key) {
            return self.hold(
                metric,
                fact,
                format!("one of several values for {period}: {value}"),
            );
        }
        match self.figures.entry(key) {
            Entry::Vacant(slot) => {
                let tag = fact.name.clone();
                slot.insert(Figure {
                    metric,
                    period,
                    value,
                    currency,
                    tag,
                });
            }
            Entry::Occupied(slot) => {
                let kept = slot.get();
                if (kept.value, kept.currency) != (value, currency) {
                    // Neither value can be trusted over the other.
                    let first = slot.remove().value;
                    self.disputed.insert(key);
                    let reason = format!("the file gives both {first} and {value} for {period}");
                    self.hold(metric, fact, reason);
                }
            }
        }
    }

    fn hold(&mut self, metric: Metric, fact: &Fact, reason: String) {
        self.held.push(HeldFact {
            metric,
            tag: fact.name.clone(),
            reason,
        });
    }
}

fn usable_period(metric: Metric, period: Option<Period>) -> Result<Period, String> {
    let period = period.ok_or("its dates are missing or not valid")?;
    match (metric.kind(), period) {
        (MetricKind::Flow | MetricKind::PerShare, Period::Duration { .. }) => Ok(period),
        (MetricKind::Balance, Period::Instant(_)) => Ok(period),
        // Results filings print share capital beside the income statement, so
        // it comes with a duration although it is the position at the end.
        (MetricKind::ShareCapital, _) => Ok(Period::Instant(period.end())),
        (MetricKind::Balance, _) => Err(format!("it covers {period} instead of one date")),
        (_, _) => Err(format!("it is dated {period} instead of covering a period")),
    }
}

fn usable_currency(metric: Metric, unit: Option<&Unit>) -> Result<Currency, String> {
    let per_share = metric.kind() == MetricKind::PerShare || metric == Metric::FaceValue;
    match unit {
        // Per-share amounts are often filed in plain rupees.
        Some(Unit::Money(currency)) => Ok(*currency),
        Some(Unit::PerShare(currency)) if per_share => Ok(*currency),
        Some(_) => Err("its unit does not fit".to_owned()),
        None => Err("it has no unit".to_owned()),
    }
}
