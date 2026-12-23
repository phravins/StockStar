use std::{
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use stockstar_core::IsinOrigin;
use stockstar_sources::{
    LocalFile,
    india::{ImportError, ResultsFile},
};
use stockstar_store::{Saved, Store};

use crate::{ImportArgs, Outcome};

pub fn run(store: &mut Store, args: ImportArgs, out: &mut impl Write) -> Result<Outcome> {
    let paths = match args.files.as_slice() {
        [] => vec![downloads()?],
        files => files.to_vec(),
    };
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            let found = xml_files(&path)?;
            writeln!(out, "{}: {} XML files", path.display(), found.len())?;
            files.extend(found.into_iter().map(|file| (file, true)));
        } else {
            files.push((path, false));
        }
    }
    ensure!(
        args.filed.is_none() || files.len() == 1,
        "--filed applies to one file; import the files one at a time"
    );
    let (mut stored, mut known, mut other, mut failed) = (0_usize, 0_usize, 0_usize, 0_usize);
    for (path, from_folder) in &files {
        let mut account = Vec::new();
        let result = import_one(store, path, &args, &mut account);
        // A folder holds other files too, and ones from an earlier run.
        match &result {
            Ok(Imported::Known) if *from_folder => known += 1,
            Err(error) if *from_folder && is_no_result(error) => other += 1,
            _ => {
                writeln!(out, "{}", path.display())?;
                out.write_all(&account)?;
                match result {
                    Ok(_) => stored += 1,
                    Err(error) => {
                        failed += 1;
                        writeln!(out, "  not imported: {error:#}")?;
                    }
                }
            }
        }
    }
    if known + other > 0 || files.is_empty() {
        writeln!(
            out,
            "\n{stored} files imported, {known} were already stored, {other} are not results"
        )?;
    }
    if files.is_empty() {
        writeln!(out, "Get results files with: stockstar results SYMBOL")?;
    }
    if failed == 0 {
        return Ok(Outcome::Good);
    }
    writeln!(
        out,
        "\n{failed} of {} files were not imported.",
        files.len()
    )?;
    Ok(Outcome::Problems)
}

pub fn downloads() -> Result<PathBuf> {
    let dirs = directories::UserDirs::new().context("cannot find your home folder")?;
    // Linux without a desktop does not say which folder it is.
    let folder = match dirs.download_dir() {
        Some(folder) => folder.to_owned(),
        None => dirs.home_dir().join("Downloads"),
    };
    Ok(folder)
}

pub fn xml_files(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = folder
        .read_dir()
        .with_context(|| format!("cannot read {}", folder.display()))?;
    let mut files = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let is_xml = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"));
        if is_xml && path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

pub fn is_no_result(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref(),
        Some(ImportError::NotResults(_) | ImportError::Xbrl(_))
    )
}

pub enum Imported {
    Stored,
    /// The same file is already there.
    Known,
}

/// Reads one file and stores its results. Only the options in `args` count here,
/// and not its files.
pub fn import_one(
    store: &mut Store,
    path: &Path,
    args: &ImportArgs,
    out: &mut impl Write,
) -> Result<Imported> {
    let file = LocalFile::read(path).context("cannot use this file")?;
    let results = ResultsFile::parse(&file, args.form)?;
    let (form, warnings) = (results.form, results.warnings.clone());
    let given = args.isin.clone().map(|isin| (isin, IsinOrigin::User));
    let isin = match (&results.isin, given, &results.symbol) {
        (None, None, Some(symbol)) => store
            .listing(symbol)?
            .and_then(|share| Some((share.id.isin()?, IsinOrigin::Listing))),
        (_, given, _) => given,
    };
    let record = results.into_record(&file, isin, args.filed, Timestamp::now())?;

    match store.save_filing(&record, args.replace)? {
        Saved::AlreadyStored { share, version } => {
            writeln!(
                out,
                "  already stored for {share} as version {version}; nothing changed"
            )?;
            writeln!(out, "  use --replace to read it again")?;
            return Ok(Imported::Known);
        }
        Saved::Stored { version } => write!(out, "  stored as version {version}: ")?,
        Saved::Replaced { version } => write!(out, "  read again as version {version}: ")?,
    }
    let count = record.figures.len();
    writeln!(
        out,
        "{}, {}, {}",
        record.company_name, record.share, record.basis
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
    Ok(Imported::Stored)
}
