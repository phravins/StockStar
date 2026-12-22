use std::io::Write;

use anyhow::{Result, bail};
use jiff::civil::Date;
use stockstar_core::Basis;
use stockstar_store::{CompanySummary, Store};

use crate::{
    Outcome,
    format::{amount, period_title},
};

pub fn companies(store: &Store, out: &mut impl Write) -> Result<Outcome> {
    let companies = store.companies()?;
    if companies.is_empty() {
        writeln!(out, "No companies yet. Add one with: stockstar import FILE")?;
        return Ok(Outcome::Good);
    }
    writeln!(
        out,
        "{:<14}{:<14}{:<9}{:>8}  {:<12}Name",
        "ISIN", "Symbol", "Kind", "Filings", "Data to"
    )?;
    for c in companies {
        let symbol = c.symbol.as_deref().unwrap_or("-");
        writeln!(
            out,
            "{:<14}{symbol:<14}{:<9}{:>8}  {:<12}{}",
            c.isin,
            c.entity_kind,
            c.filings,
            c.last_period_end.to_string(),
            c.name
        )?;
    }
    Ok(Outcome::Good)
}

pub(super) fn find(store: &Store, company: &str) -> Result<CompanySummary> {
    let mut found = store.find_companies(company)?;
    match (found.pop(), found.is_empty()) {
        (Some(one), true) => Ok(one),
        (None, _) => bail!("{company} is not stored; see `stockstar companies`"),
        (Some(last), false) => {
            let isins = found.iter().chain([&last]).map(|c| c.isin.as_str());
            let isins = isins.collect::<Vec<_>>().join(", ");
            bail!("{company} matches more than one ISIN; use one of {isins}")
        }
    }
}

pub(super) fn write_heading(company: &CompanySummary, out: &mut impl Write) -> Result<()> {
    let symbol = company.symbol.as_deref().unwrap_or("no symbol");
    writeln!(out, "{} ({symbol}, {})", company.name, company.isin)?;
    Ok(())
}

pub fn figures(
    store: &Store,
    company: &str,
    basis: Option<Basis>,
    as_of: Option<Date>,
    out: &mut impl Write,
) -> Result<Outcome> {
    let company = find(store, company)?;
    let choices = match &basis {
        Some(basis) => std::slice::from_ref(basis),
        None => &[Basis::Consolidated, Basis::Standalone][..],
    };
    let mut chosen = None;
    for &basis in choices {
        let figures = store.figures(&company.isin, basis, as_of)?;
        if !figures.is_empty() {
            chosen = Some((basis, figures));
            break;
        }
    }
    let Some((basis, figures)) = chosen else {
        bail!(
            "no figures are stored for {} with these options",
            company.name
        );
    };

    write_heading(&company, out)?;
    write!(out, "{basis} figures")?;
    match as_of {
        Some(date) => writeln!(out, " as known on {date}")?,
        None => writeln!(out)?,
    }
    let mut period = None;
    for stored in &figures {
        let figure = &stored.figure;
        if period != Some(figure.period) {
            period = Some(figure.period);
            writeln!(out, "\n{}", period_title(&figure.period))?;
        }
        writeln!(
            out,
            "  {:<30} {:>22}  {:<11} filed {} v{}  {}",
            figure.metric.label(),
            amount(figure),
            stored.standard,
            stored.filed.date,
            stored.version,
            stored.file_name
        )?;
    }
    Ok(Outcome::Good)
}

pub fn filings(store: &Store, company: &str, out: &mut impl Write) -> Result<Outcome> {
    let company = find(store, company)?;
    write_heading(&company, out)?;
    for f in store.filings(&company.isin)? {
        let audited = match f.audited {
            Some(true) => "audited",
            Some(false) => "unaudited",
            None => "audit not stated",
        };
        writeln!(out, "\n{} {}, version {}", f.basis, f.period, f.version)?;
        writeln!(out, "  {}, {audited}, {} figures", f.standard, f.figures)?;
        writeln!(
            out,
            "  filed {}, {}; ISIN {}",
            f.filed.date, f.filed.origin, f.isin_origin
        )?;
        writeln!(out, "  file {}", f.file_name)?;
        writeln!(
            out,
            "  SHA-256 {}, imported {}",
            f.sha256,
            f.fetched_at.strftime("%Y-%m-%d %H:%M UTC")
        )?;
        for held in &f.held {
            writeln!(
                out,
                "  held back: {} ({}): {}",
                held.metric.label(),
                held.tag,
                held.reason
            )?;
        }
    }
    Ok(Outcome::Good)
}
