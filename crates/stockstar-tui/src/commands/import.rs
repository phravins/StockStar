use std::{io::Write, path::Path};

use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use stockstar_sources::{LocalFile, india::ResultsFile};
use stockstar_store::{Saved, Store};

use crate::{ImportArgs, Outcome};

pub fn run(store: &mut Store, args: ImportArgs, out: &mut impl Write) -> Result<Outcome> {
    ensure!(
        args.filed.is_none() || args.files.len() == 1,
        "--filed applies to one file; import the files one at a time"
    );
    let mut failed = 0_usize;
    for path in &args.files {
        writeln!(out, "{}", path.display())?;
        if let Err(error) = import_one(store, path, &args, out) {
            // A closed output ends the run; a bad file does not stop the rest.
            if error.is::<std::io::Error>() {
                return Err(error);
            }
            failed += 1;
            writeln!(out, "  not imported: {error:#}")?;
        }
    }
    if failed == 0 {
        return Ok(Outcome::Good);
    }
    writeln!(
        out,
        "\n{failed} of {} files were not imported.",
        args.files.len()
    )?;
    Ok(Outcome::Problems)
}

fn import_one(
    store: &mut Store,
    path: &Path,
    args: &ImportArgs,
    out: &mut impl Write,
) -> Result<()> {
    let file = LocalFile::read(path).context("cannot use this file")?;
    let results = ResultsFile::parse(&file, args.form)?;
    let (form, warnings) = (results.form, results.warnings.clone());
    let record = results.into_record(&file, args.isin.clone(), args.filed, Timestamp::now())?;

    match store.save_filing(&record, args.replace)? {
        Saved::AlreadyStored { isin, version } => {
            writeln!(
                out,
                "  already stored for {isin} as version {version}; nothing changed"
            )?;
            writeln!(out, "  use --replace to read it again")?;
            return Ok(());
        }
        Saved::Stored { version } => write!(out, "  stored as version {version}: ")?,
        Saved::Replaced { version } => write!(out, "  read again as version {version}: ")?,
    }
    let count = record.figures.len();
    writeln!(
        out,
        "{}, {}, {}",
        record.company_name, record.isin, record.basis
    )?;
    writeln!(
        out,
        "  {count} figures for {}, layout {form}",
        record.period
    )?;
    writeln!(
        out,
        "  ISIN {}; filed {}, {}",
        record.isin_origin, record.filed.date, record.filed.origin
    )?;
    for warning in warnings {
        writeln!(out, "  note: {warning}")?;
    }
    for held in &record.held {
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
