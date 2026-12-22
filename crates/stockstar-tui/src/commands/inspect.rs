use std::{io::Write, path::Path};

use anyhow::{Context, Result};
use stockstar_core::clean_text;
use stockstar_sources::{
    LocalFile,
    india::{ResultsFile, ResultsForm},
    xbrl::{Instance, Unit},
};

use crate::{Outcome, format::amount};

pub fn run(path: &Path, form: Option<ResultsForm>, out: &mut impl Write) -> Result<Outcome> {
    let file = LocalFile::read(path).context("cannot use this file")?;
    let results = ResultsFile::parse(&file, form)?;

    let missing = "not in the file".to_owned();
    let isin = results.isin.as_ref().map(ToString::to_string);
    let uploaded = results
        .uploaded
        .map(|u| format!("{} (from the file name)", u.date));
    let audited = match results.audited {
        Some(true) => "audited",
        Some(false) => "unaudited",
        None => "not in the file",
    };
    let details = [
        ("Company", results.company_name.clone()),
        ("Symbol", results.symbol.clone().unwrap_or(missing.clone())),
        ("ISIN", isin.unwrap_or(missing.clone())),
        ("Basis", results.basis.to_string()),
        ("Period", results.period.to_string()),
        (
            "Filed",
            uploaded.unwrap_or("not in the file name".to_owned()),
        ),
        ("Audit", audited.to_owned()),
        ("Layout", results.form.to_string()),
        ("Standard", results.form.standard().to_string()),
        ("Printed in", results.rounding.clone().unwrap_or(missing)),
        ("SHA-256", file.sha256.clone()),
    ];
    for (label, value) in details {
        writeln!(out, "{label:<11}{value}")?;
    }
    for warning in &results.warnings {
        writeln!(out, "Note       {warning}")?;
    }

    writeln!(out, "\nFigures that would be stored")?;
    for figure in &results.figures {
        let period = figure.period;
        writeln!(
            out,
            "  {:<30} {period:<23} {:>22}  {}",
            figure.metric.label(),
            amount(figure),
            figure.tag
        )?;
    }
    if !results.held.is_empty() {
        writeln!(out, "\nHeld back")?;
        for held in &results.held {
            writeln!(
                out,
                "  {:<30} {}: {}",
                held.metric.label(),
                held.tag,
                held.reason
            )?;
        }
    }
    if !results.unmapped.is_empty() {
        writeln!(out, "\nNumbers with tags that StockStar does not use")?;
        for fact in &results.unmapped {
            let period = fact
                .period
                .map_or("no valid period".to_owned(), |p| p.to_string());
            writeln!(out, "  {period:<23} {:>22}  {}", fact.value, fact.tag)?;
        }
    }
    Ok(Outcome::Good)
}

/// Lists the file as it is, which shows the real tag names when a file is
/// refused or a figure is missing.
pub fn raw(path: &Path, out: &mut impl Write) -> Result<Outcome> {
    const LONGEST_VALUE: usize = 60;

    let file = LocalFile::read(path).context("cannot use this file")?;
    let instance = Instance::parse(&file.bytes)?;
    for schema in &instance.schema_refs {
        writeln!(out, "Schema {schema}")?;
    }
    for fact in &instance.facts {
        let context = instance.context(fact);
        let period = context.and_then(|c| c.period);
        let period = period.map_or("no valid period".to_owned(), |p| p.to_string());
        let part = if context.is_some_and(|c| c.has_dimensions) {
            "part"
        } else {
            ""
        };
        let unit = match instance.unit(fact) {
            Some(Unit::Money(currency)) => currency.to_string(),
            Some(Unit::PerShare(currency)) => format!("{currency}/share"),
            Some(Unit::Shares) => "shares".to_owned(),
            Some(Unit::Pure) => "number".to_owned(),
            Some(Unit::Other(name)) => name.clone(),
            None => String::new(),
        };
        let value = clean_text(fact.value.as_deref().unwrap_or("(empty)"));
        let mut shown: String = value.chars().take(LONGEST_VALUE).collect();
        if shown.len() < value.len() {
            shown.push_str("...");
        }
        let tag = clean_text(&fact.name);
        writeln!(out, "{period:<23} {part:<5}{tag} = {shown} {unit}")?;
    }
    writeln!(
        out,
        "\n{} facts. \"part\" marks a value for one segment or other part.",
        instance.facts.len()
    )?;
    Ok(Outcome::Good)
}
