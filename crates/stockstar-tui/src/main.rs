//! The `stockstar` program: a dashboard that fills the terminal, and a command
//! for each thing that it does.

mod commands;
mod dashboard;
mod format;
mod logo;
mod sync;

#[cfg(test)]
#[path = "../../stockstar-sources/tests/support/fake_server.rs"]
mod fake_server;

use std::{
    future::Future,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
};

use anyhow::{Context, Result, ensure};
use clap::{CommandFactory, Parser, Subcommand};
use commands::{export::FileKind, prices::Sources};
use jiff::{Timestamp, civil::Date};
use stockstar_core::{Basis, Isin, parse_date};
use stockstar_sources::{india::ResultsForm, upstox::Upstox};
use stockstar_store::Store;

#[derive(Parser)]
#[command(
    name = "stockstar",
    // Otherwise it is the name of the file, on Windows with .exe at its end.
    bin_name = "stockstar",
    version,
    about = logo::ABOUT,
    before_help = logo::LOGO,
    after_help = logo::FIRST_STEPS
)]
struct Cli {
    /// The database file [default: stockstar.db in your data folder]
    #[arg(long, global = true, env = "STOCKSTAR_DB", value_name = "FILE")]
    db: Option<PathBuf>,

    /// Without one the dashboard opens.
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the dashboard, as `stockstar` alone does
    Dashboard {
        /// Show what is stored, and fetch nothing until you press r
        #[arg(long)]
        offline: bool,
    },
    /// Find a share on NSE, BSE or an exchange in the United States
    Search {
        /// One or more words, for example: tata steel
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// Fetch the daily prices and the results that are missing
    Fetch {
        /// Symbols, ISINs or BSE numbers, or US:SYMBOL [default: every stored company]
        companies: Vec<String>,
        /// Fetch every share on NSE and BSE, which takes over two hours the first time
        #[arg(long, conflicts_with = "companies")]
        all: bool,
        /// Go back to this date [default: 10 years on the first fetch, 5 in the United States
        /// without a key]
        #[arg(long, value_name = "YYYY-MM-DD", value_parser = date)]
        from: Option<Date>,
    },
    /// Show a company's stored daily prices
    Prices {
        /// Symbol, ISIN or BSE number, or US:SYMBOL
        company: String,
        /// How many of the latest days to show
        #[arg(long, default_value_t = 10)]
        days: u32,
    },
    /// Say which results a rating of a company still needs, and where to get them
    Results {
        /// Symbol, ISIN or BSE number, or US:SYMBOL
        company: String,
        /// Open the page with the files in the browser
        #[arg(long)]
        open: bool,
    },
    /// Import results (XBRL files) that you downloaded from NSE or BSE
    Import(ImportArgs),
    /// Rate companies from 1 to 5 stars, or say what is missing
    Rate {
        /// Symbol, ISIN or BSE number, or US:SYMBOL, for the full account [default: a list of all companies]
        company: Option<String>,
        /// standalone or consolidated [default: consolidated, if stored]
        #[arg(long)]
        basis: Option<Basis>,
    },
    /// Write a company's data as PDF, Excel and CSV files
    Export(ExportArgs),
    /// Show a company's figures and where each one came from
    Show {
        /// Symbol, ISIN or BSE number, or US:SYMBOL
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
        /// Symbol, ISIN or BSE number, or US:SYMBOL
        company: String,
    },
    /// List the stored companies
    Companies,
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
    /// Compare stored figures with published ones that you typed into TOML files
    Verify {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

#[derive(clap::Args, Default)]
struct ImportArgs {
    /// Files, or folders with files [default: your Downloads folder]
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

#[derive(clap::Args)]
struct ExportArgs {
    /// Symbol, ISIN or BSE number, or US:SYMBOL
    company: String,
    /// One kind of file, or several with commas [default: all three]
    #[arg(long, value_delimiter = ',')]
    format: Vec<FileKind>,
    /// The folder for the files [default: your Downloads folder]
    #[arg(long, value_name = "FOLDER")]
    to: Option<PathBuf>,
    /// standalone or consolidated [default: consolidated, if stored]
    #[arg(long)]
    basis: Option<Basis>,
    /// Use the stored prices, without fetching the latest days first
    #[arg(long)]
    offline: bool,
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
    let command = match cli.command {
        Some(command) => command,
        None if can_draw() => Command::Dashboard { offline: false },
        None => {
            // It cannot be shown when nobody reads it, which is no problem.
            let _ = Cli::command().print_help();
            return ExitCode::SUCCESS;
        }
    };
    let mut out = io::stdout().lock();
    let result = run(command, cli.db, &mut out).and_then(|outcome| {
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

/// Whether a person sits at a terminal that can show the dashboard.
fn can_draw() -> bool {
    let is_simple = std::env::var_os("TERM").is_some_and(|name| name == "dumb");
    io::stdin().is_terminal() && io::stdout().is_terminal() && !is_simple
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    let io_error = error.downcast_ref::<io::Error>();
    io_error.is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}

fn run(command: Command, db: Option<PathBuf>, out: &mut impl Write) -> Result<Outcome> {
    match command {
        Command::Dashboard { offline } => {
            ensure!(can_draw(), "the dashboard needs a terminal window");
            dashboard::run(&database(db)?, offline)?;
            Ok(Outcome::Good)
        }
        Command::Import(args) => commands::import::run(&mut open_store(db)?, args, out),
        Command::Inspect {
            file, raw: true, ..
        } => commands::inspect::raw(&file, out),
        Command::Inspect { file, form, .. } => commands::inspect::run(&file, form, out),
        Command::Results { company, open } => {
            let (mut store, now) = (open_store(db)?, Timestamp::now());
            if store.find_companies(&company)?.is_empty() {
                let upstox = Upstox::new()?;
                wait(async {
                    commands::shares::refresh(&mut store, &upstox, now, out).await?;
                    Ok(Outcome::Good)
                })?;
            }
            commands::results::needed(&store, &company, open, now, out)
        }
        Command::Companies => commands::show::companies(&open_store(db)?, out),
        Command::Show {
            company,
            basis,
            as_of,
        } => commands::show::figures(&open_store(db)?, &company, basis, as_of, out),
        Command::Filings { company } => commands::show::filings(&open_store(db)?, &company, out),
        Command::Search { text } => {
            let (mut store, upstox, now) = (open_store(db)?, Upstox::new()?, Timestamp::now());
            let text = text.join(" ");
            wait(commands::shares::search(
                &mut store, &upstox, &text, now, out,
            ))
        }
        Command::Fetch {
            companies,
            all,
            from,
        } => {
            let (mut store, sources, now) = (open_store(db)?, Sources::new()?, Timestamp::now());
            let fetched = wait(commands::prices::fetch(
                &mut store, sources, &companies, all, from, now, out,
            ));
            commands::shares::watch(&mut store, &companies)?;
            fetched
        }
        Command::Prices { company, days } => {
            commands::prices::show(&open_store(db)?, &company, days, Timestamp::now(), out)
        }
        Command::Rate { company, basis } => {
            let (store, now) = (open_store(db)?, Timestamp::now());
            match company {
                Some(company) => commands::rate::one(&store, &company, basis, now, out),
                None => commands::rate::all(&store, basis, now, out),
            }
        }
        Command::Export(args) => {
            let (mut store, now) = (open_store(db)?, Timestamp::now());
            let sources = (!args.offline).then(Sources::new).transpose()?;
            let company = args.company.clone();
            let written = wait(commands::export::run(&mut store, sources, args, now, out));
            commands::shares::watch(&mut store, &[company])?;
            written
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

fn database(path: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) = path {
        return Ok(path);
    }
    let dirs = directories::ProjectDirs::from("", "", "stockstar")
        .context("cannot find your data folder; give the database with --db")?;
    let folder = dirs.data_dir();
    std::fs::create_dir_all(folder)
        .with_context(|| format!("cannot create {}", folder.display()))?;
    Ok(folder.join("stockstar.db"))
}

fn open_store(path: Option<PathBuf>) -> Result<Store> {
    let path = database(path)?;
    Store::open(&path).with_context(|| format!("cannot open {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_has_every_command_and_option() {
        let guide = include_str!("../../../docs/commands.md");
        let program = Cli::command();
        for command in program.get_subcommands() {
            let name = command.get_name();
            let start = format!("\n## {name}\n");
            let (_, section) = guide
                .split_once(&start)
                .unwrap_or_else(|| panic!("docs/commands.md has no part about `{name}`"));
            let section = section.split("\n## ").next().unwrap_or(section);
            for option in command.get_arguments().filter_map(|arg| arg.get_long()) {
                assert!(
                    section.contains(&format!("`--{option}")),
                    "docs/commands.md does not explain `{name} --{option}`"
                );
            }
        }
    }
}
