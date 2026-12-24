//! Writes one company's data as PDF, Excel and CSV files.

use std::io::Write;

use anyhow::{Context, Result};
use clap::ValueEnum;
use jiff::{Timestamp, civil::Date};
use stockstar_core::{Market, to_india_time};
use stockstar_export::{PriceQuality, Report, csv_files, pdf, workbook};
use stockstar_store::{CompanySummary, Store};

use super::{
    import::downloads,
    prices::{self, Sources},
    rate::rate,
    shares::listing_of,
    show::{figures_in_force, find, write_heading},
};
use crate::{ExportArgs, Outcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum FileKind {
    Pdf,
    #[value(alias = "xlsx")]
    Excel,
    Csv,
}

pub async fn run(
    store: &mut Store,
    sources: Option<Sources>,
    args: ExportArgs,
    now: Timestamp,
    out: &mut impl Write,
) -> Result<Outcome> {
    if let Some(sources) = sources {
        let names = std::slice::from_ref(&args.company);
        let fetched = prices::fetch(store, sources, names, false, None, now, out).await;
        // Older data is still worth writing, and the files say how old it is.
        if let Err(error) = fetched {
            if store.find_companies(&args.company)?.is_empty() {
                return Err(error);
            }
            writeln!(out, "note: the prices are not up to date: {error:#}")?;
        }
    }
    let company = find(store, &args.company)?;
    let report = gather(store, &company, &args, now)?;
    let folder = args.to.map_or_else(downloads, Ok)?;
    std::fs::create_dir_all(&folder)
        .with_context(|| format!("cannot create {}", folder.display()))?;

    // The two countries use some symbols for different companies.
    let country = match company.share.market() {
        Market::India => "",
        Market::UnitedStates => "US-",
    };
    let start = format!("{country}{}-{}", file_name(&report.symbol), report.made);
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let wanted = |kind| args.format.is_empty() || args.format.contains(&kind);
    if wanted(FileKind::Pdf) {
        files.push((format!("{start}.pdf"), pdf(&report)?));
    }
    if wanted(FileKind::Excel) {
        files.push((format!("{start}.xlsx"), workbook(&report)?));
    }
    if wanted(FileKind::Csv) {
        let parts = csv_files(&report)?.into_iter();
        files.extend(parts.map(|(part, bytes)| (format!("{start}-{part}.csv"), bytes)));
    }

    // All files first, so that none is missing when nobody reads the output.
    let mut written = Vec::new();
    for (name, bytes) in files {
        let path = folder.join(name);
        std::fs::write(&path, bytes).with_context(|| {
            format!(
                "cannot write {}; close it first if another program has it open",
                path.display()
            )
        })?;
        written.push(path);
    }
    write_heading(&company, out)?;
    for path in written {
        writeln!(out, "  {}", path.display())?;
    }
    if report.figures.is_empty() {
        writeln!(
            out,
            "No results are stored, so the files hold prices only. See: stockstar results {}",
            report.share.typed(&report.symbol)
        )?;
    }
    Ok(Outcome::Good)
}

fn gather(
    store: &Store,
    company: &CompanySummary,
    args: &ExportArgs,
    now: Timestamp,
) -> Result<Report> {
    let share = &company.share;
    let listing = listing_of(store, company)?;
    let found = figures_in_force(store, company, args.basis, None)?;
    let service = found.as_ref().and_then(|found| found.asked());
    let (basis, figures) = found.map(|found| (found.basis, found.figures)).unzip();
    let assessment = rate(store, company, args.basis, now)?.map(|(_, assessment)| assessment);
    let quality = store.price_history(share)?.map(|history| PriceQuality {
        asked: Some((history.asked_from, history.asked_to)),
        compared_days: history.compared_days,
        missing_days: history.missing_days,
        held: history.held,
        disputed: history.disputed,
        source: history.source,
    });
    Ok(Report {
        name: company.name.clone(),
        symbol: listing.symbol.clone(),
        share: share.clone(),
        traded_on: listing.traded_on().to_owned(),
        made: to_india_time(now).date(),
        basis,
        figures: figures.unwrap_or_default(),
        service: service.map(|service| service.name),
        newer: company.newer.clone(),
        prices: store.prices_since(share, Date::MIN)?,
        other_closes: store.other_closes(share)?,
        quality: quality.unwrap_or_default(),
        assessment,
    })
}

/// A symbol such as M&M as a part of a file name.
fn file_name(symbol: &str) -> String {
    let safe = |letter: char| letter.is_ascii_alphanumeric() || letter == '-';
    let letters = symbol.chars();
    letters.map(|l| if safe(l) { l } else { '_' }).collect()
}
