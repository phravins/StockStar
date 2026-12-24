use std::io::Write;

use anyhow::{Result, bail};
use jiff::civil::Date;
use stockstar_core::{
    Basis, DateOrigin, EntityKind, HeldFact, Market, StoredFigure,
    rating::{self, Evidence, Service},
    to_india_time,
};
use stockstar_store::{CompanySummary, Store, StoredResults};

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

pub fn find(store: &Store, company: &str) -> Result<CompanySummary> {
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

/// What stands next to every result of a data service.
pub const NOT_OFFICIAL: &str = "data service, not the official filing";

/// The results that count for a company.
pub struct InForce {
    pub basis: Basis,
    pub kind: Option<EntityKind>,
    pub figures: Vec<StoredFigure>,
    /// The data service that the figures are from, if they are not from
    /// filings. Its own list of figures is empty here.
    pub service: Option<StoredResults>,
}

impl InForce {
    /// What the rating has to know about the data service.
    pub fn asked(&self) -> Option<Service> {
        self.service.as_ref().map(|service| Service {
            name: service.source.label(),
            market_value: service.market_value,
            asked_on: to_india_time(service.fetched_at).date(),
        })
    }

    /// The end of the latest year, if there are enough years for a rating.
    fn latest_year(&self) -> Option<Date> {
        rating::latest_year(&Evidence {
            kind: self.kind?,
            basis: self.basis,
            figures: &self.figures,
            prices: &[],
            prices_to: None,
            rescaled_on: None,
            today: Date::MAX,
            us: None,
            service: self.asked(),
        })
    }
}

/// The figures on the given basis, or else on the first basis that has any.
/// Consolidated comes first, because the shares are a part of the whole group.
///
/// The figures of a data service count only while the filings do not hold the
/// years of a rating, or end earlier. The two are never mixed.
pub fn figures_in_force(
    store: &Store,
    company: &CompanySummary,
    basis: Option<Basis>,
    as_of: Option<Date>,
) -> Result<Option<InForce>> {
    let choices = match &basis {
        Some(basis) => std::slice::from_ref(basis),
        None => &[Basis::Consolidated, Basis::Standalone][..],
    };
    let mut official = None;
    for &basis in choices {
        let figures = store.figures(&company.share, basis, as_of)?;
        if !figures.is_empty() {
            official = Some(InForce {
                basis,
                kind: company.entity_kind,
                figures,
                service: None,
            });
            break;
        }
    }
    // What a service says today was not known on an earlier day.
    let collected = match as_of {
        None => store.collected(&company.share)?,
        Some(_) => None,
    };
    let fits = |found: &StoredResults| choices.contains(&found.basis) && !found.figures.is_empty();
    let Some(mut service) = collected.filter(fits) else {
        return Ok(official);
    };
    let collected = InForce {
        basis: service.basis,
        kind: Some(service.entity_kind),
        figures: std::mem::take(&mut service.figures),
        service: Some(service),
    };
    let of_service = collected.latest_year();
    let official = official.filter(|official| official.latest_year() >= of_service);
    Ok(Some(official.unwrap_or(collected)))
}

pub fn figures(
    store: &Store,
    company: &str,
    basis: Option<Basis>,
    as_of: Option<Date>,
    out: &mut impl Write,
) -> Result<Outcome> {
    let company = find(store, company)?;
    let Some(found) = figures_in_force(store, &company, basis, as_of)? else {
        bail!(
            "no figures are stored for {} with these options",
            company.name
        );
    };

    write_heading(&company, out)?;
    write!(out, "{} figures", found.basis)?;
    if let Some(service) = &found.service {
        write!(out, " from {}, a {NOT_OFFICIAL}", service.source)?;
    }
    match as_of {
        Some(date) => writeln!(out, " as known on {date}")?,
        None => writeln!(out)?,
    }
    if let Some(newer) = &company.newer {
        writeln!(out, "Note: {newer}")?;
    }
    let mut period = None;
    for stored in &found.figures {
        let figure = &stored.figure;
        if period != Some(figure.period) {
            period = Some(figure.period);
            writeln!(out, "\n{}", figure.period.title())?;
        }
        writeln!(
            out,
            "  {:<36} {:>22}  {:<11} {}  {}",
            figure.metric.label(),
            amount(figure),
            stored.standard,
            known_since(stored),
            stored.file_name
        )?;
    }
    Ok(Outcome::Good)
}

/// When the figure was filed, or fetched from a data service.
pub fn known_since(stored: &StoredFigure) -> String {
    match stored.filed.origin {
        DateOrigin::Fetched => format!("fetched {}", stored.filed.date),
        _ => format!("filed {} v{}", stored.filed.date, stored.version),
    }
}

pub fn filings(store: &Store, company: &str, out: &mut impl Write) -> Result<Outcome> {
    let company = find(store, company)?;
    write_heading(&company, out)?;
    if let Some(found) = store.collected(&company.share)? {
        writeln!(
            out,
            "\n{} results from {}, a {NOT_OFFICIAL}",
            found.basis, found.source
        )?;
        writeln!(
            out,
            "  {} figures, fetched {}\n  SHA-256 {}",
            found.figures.len(),
            found.fetched_at.strftime("%Y-%m-%d %H:%M UTC"),
            found.sha256
        )?;
        write_held(&found.held, out)?;
    }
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
        write_held(&f.held, out)?;
    }
    Ok(Outcome::Good)
}

fn write_held(held: &[HeldFact], out: &mut impl Write) -> Result<()> {
    for held in held {
        writeln!(
            out,
            "  held back: {} ({}): {}",
            held.metric.label(),
            held.tag,
            held.reason
        )?;
    }
    Ok(())
}
