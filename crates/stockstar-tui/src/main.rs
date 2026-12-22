//! The `stockstar` program. For now it is a set of commands; the full-screen
//! interface will be added to the same program.

mod commands;
mod format;
mod sync;
mod vault;

#[cfg(test)]
#[path = "../../stockstar-sources/tests/support/fake_kite.rs"]
mod fake_kite;

use std::{
    future::Future,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use jiff::{Timestamp, civil::Date};
use stockstar_core::{Basis, Isin, parse_date};
use stockstar_sources::{india::ResultsForm, kite::Kite};
use stockstar_store::Store;
use vault::{Keyring, Vault};

/// Rates listed companies using only data whose source can be traced.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// The database file [default: stockstar.db in your data folder]
    #[arg(long, global = true, env = "STOCKSTAR_DB", value_name = "FILE")]
    db: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Import financial results (XBRL files) that you downloaded from NSE
    Import(ImportArgs),
    /// Show what a results file contains, without storing anything
    Inspect {
        file: PathBuf,
        /// The layout, if it is detected wrongly: ind-as, nbfc, banking or non-ind-as
        #[arg(long)]
        form: Option<ResultsForm>,
        /// List every tag and value in the file, also when it cannot be imported
        #[arg(long, conflicts_with = "form")]
        raw: bool,
    },
    /// List the stored companies
    Companies,
    /// Show a company's figures and where each one came from
    Show {
        /// ISIN or symbol
        company: String,
        /// standalone or consolidated [default: consolidated, if stored]
        #[arg(long)]
        basis: Option<Basis>,
        /// Use only filings made on or before this date
        #[arg(long, value_name = "YYYY-MM-DD", value_parser = date)]
        as_of: Option<Date>,
    },
    /// List a company's filings, their versions and any figures held back
    Filings {
        /// ISIN or symbol
        company: String,
    },
    /// Log in to Kite Connect, which is needed once a day to fetch prices
    Login,
    /// End the Kite login
    Logout {
        /// Also remove the API key and secret from your keyring
        #[arg(long)]
        forget_app: bool,
    },
    /// Fetch the daily prices that are missing from Kite
    Fetch {
        /// ISINs or symbols [default: every stored company]
        companies: Vec<String>,
        /// Go back to this date [default: 10 years on the first fetch]
        #[arg(long, value_name = "YYYY-MM-DD", value_parser = date)]
        from: Option<Date>,
    },
    /// Show a company's stored daily prices
    Prices {
        /// ISIN or symbol
        company: String,
        /// How many of the latest days to show
        #[arg(long, default_value_t = 10)]
        days: u32,
    },
    /// Compare stored figures with published ones that you typed into TOML files
    Verify {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

#[derive(clap::Args)]
struct ImportArgs {
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// The company's ISIN, needed when the file does not state it
    #[arg(long)]
    isin: Option<Isin>,
    /// The day the result was filed, needed when the file name does not show it
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = date)]
    filed: Option<Date>,
    /// The layout, if it is detected wrongly: ind-as, nbfc, banking or non-ind-as
    #[arg(long)]
    form: Option<ResultsForm>,
    /// Read a file again that is already stored, to correct its ISIN or layout
    #[arg(long)]
    replace: bool,
}

fn date(raw: &str) -> Result<Date, &'static str> {
    parse_date(raw).ok_or("write the date as YYYY-MM-DD")
}

/// Whether everything that was asked for worked out.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Good,
    Problems,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut out = io::stdout().lock();
    let result = run(cli, &mut out).and_then(|outcome| {
        out.flush()?;
        Ok(outcome)
    });
    match result {
        Ok(Outcome::Good) => ExitCode::SUCCESS,
        Ok(Outcome::Problems) => ExitCode::FAILURE,
        // The reader of the output, for example `head`, has seen enough.
        Err(error) if is_broken_pipe(&error) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    let io_error = error.downcast_ref::<io::Error>();
    io_error.is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}

fn run(cli: Cli, out: &mut impl Write) -> Result<Outcome> {
    let db = cli.db;
    match cli.command {
        Command::Import(args) => commands::import::run(&mut open_store(db)?, args, out),
        Command::Inspect {
            file, raw: true, ..
        } => commands::inspect::raw(&file, out),
        Command::Inspect { file, form, .. } => commands::inspect::run(&file, form, out),
        Command::Companies => commands::show::companies(&open_store(db)?, out),
        Command::Show {
            company,
            basis,
            as_of,
        } => commands::show::figures(&open_store(db)?, &company, basis, as_of, out),
        Command::Filings { company } => commands::show::filings(&open_store(db)?, &company, out),
        Command::Login => {
            let kite = Kite::new()?;
            let mut terminal = commands::login::Terminal;
            wait(commands::login::login(
                &Vault(Keyring::new()),
                &mut terminal,
                &kite,
                out,
            ))
        }
        Command::Logout { forget_app } => {
            let kite = Kite::new()?;
            wait(commands::login::logout(
                &Vault(Keyring::new()),
                &kite,
                forget_app,
                out,
            ))
        }
        Command::Fetch { companies, from } => {
            let (mut store, kite, now) = (open_store(db)?, Kite::new()?, Timestamp::now());
            let vault = Vault(Keyring::new());
            wait(commands::prices::fetch(
                &mut store, &vault, kite, &companies, from, now, out,
            ))
        }
        Command::Prices { company, days } => {
            commands::prices::show(&open_store(db)?, &company, days, Timestamp::now(), out)
        }
        Command::Verify { files } => commands::verify::run(&open_store(db)?, &files, out),
    }
}

/// Runs a command that uses the network. One thread is enough, because the
/// work is waiting.
fn wait(work: impl Future<Output = Result<Outcome>>) -> Result<Outcome> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(work)
}

fn open_store(path: Option<PathBuf>) -> Result<Store> {
    let path = match path {
        Some(path) => path,
        None => {
            let dirs = directories::ProjectDirs::from("", "", "stockstar")
                .context("cannot find your data folder; give the database with --db")?;
            let folder = dirs.data_dir();
            std::fs::create_dir_all(folder)
                .with_context(|| format!("cannot create {}", folder.display()))?;
            folder.join("stockstar.db")
        }
    };
    Store::open(&path).with_context(|| format!("cannot open {}", path.display()))
}
