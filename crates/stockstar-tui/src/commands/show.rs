use std::io::Write;

use anyhow::{Result, bail};
use jiff::civil::Date;
use stockstar_core::{Basis, EntityKind, Market, StoredFigure};
use stockstar_store::{CompanySummary, Store};

use crate::{Outcome, format::amount};

pub fn companies(store: &Store, out: &mut impl Write) -> Result<Outcome> {
    let companies = store.companies()?;
    if companies.is_empty() {
        writeln!(
            out,
            "No companies yet. Add one with: stockstar fetch SYMBOL"
        )?;
        return Ok(Outcome::Good);
    }
    writeln!(
        out,
        "{:<14}{:<14}{:<9}{:>8}  {:<12}Name",
        "ID", "Symbol", "Kind", "Filings", "Data to"
    )?;
    for c in companies {
        let symbol = c.symbol.as_deref().unwrap_or("-");
        let kind = c.entity_kind.map_or("-", EntityKind::label);
        let last = c
            .last_period_end
            .map_or("-".to_owned(), |day| day.to_string());
        writeln!(
            out,
            "{:<14}{symbol:<14}{kind:<9}{:>8}  {last:<12}{}",
            c.share, c.filings, c.name
        )?;
    }
    Ok(Outcome::Good)
}

pub(super) fn find(store: &Store, company: &str) -> Result<CompanySummary> {
    let mut found = store.find_companies(company)?;
    // A symbol that is used in both countries stands for the share in India.
    let is_in_india = |found: &CompanySummary| found.share.market() == Market::India;
    if found.iter().any(is_in_india) {
        found.retain(is_in_india);
    }
    // Its number on BSE is known only from the list.
    if found.is_empty()
        && let Some(share) = store.listing(company)?
    {
        found = store.find_companies(share.id.as_str())?;
    }
    match (found.pop(), found.is_empty()) {
        (Some(one), true) => Ok(one),
        (None, _) => match store.listing(company)? {
            Some(share) => bail!(
                "nothing is stored for {}; get its prices with `stockstar fetch {}`",
                share.name,
                share.id.typed(&share.symbol)
            ),
            None => bail!("{company} is not stored; look for it with `stockstar search`"),
        },
        (Some(last), false) => {
            let isins = found.iter().chain([&last]).map(|c| c.share.as_str());
            let isins = isins.collect::<Vec<_>>().join(", ");
            bail!("{company} matches more than one ISIN; use one of {isins}")
        }
    }
}

pub(super) fn write_heading(company: &CompanySummary, out: &mut impl Write) -> Result<()> {
    let symbol = company.symbol.as_deref().unwrap_or("no symbol");
    match company.share.market() {
        Market::India => writeln!(out, "{} ({symbol}, {})", company.name, company.share)?,
        Market::UnitedStates => writeln!(out, "{} ({})", company.name, company.share)?,
    }
    Ok(())
}

/// The figures on the given basis, or else on the first basis that has any.
/// Consolidated comes first, because the shares are a part of the whole group.
pub(super) fn figures_in_force(
    store: &Store,
    company: &CompanySummary,
    basis: Option<Basis>,
    as_of: Option<Date>,
) -> Result<Option<(Basis, Vec<StoredFigure>)>> {
    let choices = match &basis {
        Some(basis) => std::slice::from_ref(basis),
        None => &[Basis::Consolidated, Basis::Standalone][..],
    };
    for &basis in choices {
        let figures = store.figures(&company.share, basis, as_of)?;
        if !figures.is_empty() {
            return Ok(Some((basis, figures)));
        }
    }
    Ok(None)
}

pub fn figures(
    store: &Store,
    company: &str,
    basis: Option<Basis>,
    as_of: Option<Date>,
    out: &mut impl Write,
) -> Result<Outcome> {
    let company = find(store, company)?;
    let Some((basis, figures)) = figures_in_force(store, &company, basis, as_of)? else {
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
    if let Some(newer) = &company.newer {
        writeln!(out, "Note: {newer}")?;
    }
    let mut period = None;
    for stored in &figures {
        let figure = &stored.figure;
        if period != Some(figure.period) {
            period = Some(figure.period);
            writeln!(out, "\n{}", figure.period.title())?;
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
    for f in store.filings(&company.share)? {
        let audited = match f.audited {
            Some(true) => "audited",
            Some(false) => "unaudited",
            None => "audit not stated",
        };
        writeln!(out, "\n{} {}, version {}", f.basis, f.period, f.version)?;
        writeln!(out, "  {}, {audited}, {} figures", f.standard, f.figures)?;
        writeln!(
            out,
            "  filed {}, {}; {} {}",
            f.filed.date,
            f.filed.origin,
            if company.share.isin().is_some() {
                "ISIN"
            } else {
                "company"
            },
            f.isin_origin
        )?;
        writeln!(
            out,
            "  {} {}",
            if company.share.isin().is_some() {
                "file"
            } else {
                "SEC filing"
            },
            f.file_name
        )?;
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
