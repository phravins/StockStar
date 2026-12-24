//! Does the slow work on threads of its own, so that the screens never wait.
//! Each has its own connection to the database, and the screens read what they
//! stored.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use anyhow::{Context, Result};
use jiff::Timestamp;
use stockstar_core::{Basis, Listing, Market, SourceKind, clean_text, to_india_time};
use stockstar_sources::{
    fincrux::{Fincrux, FincruxError},
    key::{Key, KeyFile, Service},
    twelvedata::TwelveData,
    upstox::{Exchange, Upstox},
};
use stockstar_store::Store;

use crate::{
    ExportArgs, ImportArgs, Outcome,
    commands::{
        export,
        import::{Imported, import_one, is_no_result},
        prices::{self, Sources},
        results::{self, FromService, open_all},
        shares,
    },
    dashboard::today::Today,
    sync, wait,
};

/// Work for a thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// Get the lists of shares if they are missing or old.
    Lists,
    /// Fetch the missing prices of these shares.
    Prices {
        market: Market,
        shares: Vec<String>,
        /// Whether the user has a key for the fast source.
        fast: bool,
    },
    /// Fetch the results of these companies.
    Results {
        market: Market,
        shares: Vec<String>,
    },
    /// Compare the prices of these shares with a second source.
    Compare {
        shares: Vec<String>,
    },
    /// Ask for the price of today so far of a share in India.
    Today {
        share: String,
    },
    Import {
        files: Vec<PathBuf>,
    },
    /// Write the files of one company into the Downloads folder.
    Export {
        share: String,
    },
    /// Try a key, and save it when it is accepted.
    Connect(Service, Key),
}

impl Task {
    /// What has to wait for each other, because a source allows only so many
    /// requests. Everything else goes on side by side.
    fn lane(&self) -> usize {
        match self {
            Self::Lists | Self::Import { .. } | Self::Export { .. } => 0,
            Self::Today { .. } | Self::Connect(..) => 1,
            Self::Results { market, .. } => match market {
                Market::India => 2,
                Market::UnitedStates => 3,
            },
            Self::Prices { market, fast, .. } => match (market, fast) {
                (Market::India, _) => 4,
                (Market::UnitedStates, true) => 5,
                (Market::UnitedStates, false) => 6,
            },
            Self::Compare { .. } => 7,
        }
    }

    /// The shares whose prices it fetches.
    pub fn of_prices(&self) -> Option<Vec<String>> {
        match self {
            Self::Prices { shares, .. } => Some(shares.clone()),
            _ => None,
        }
    }

    /// Whether it is done without a word, because it comes every minute.
    pub fn is_silent(&self) -> bool {
        matches!(self, Self::Today { .. })
    }
}

const LANES: usize = 8;

/// What became of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    Listed,
    Waiting,
    Stored,
    AlreadyStored,
    NoResults,
    Failed,
}

pub enum News {
    Started(Task),
    /// One line of the account of the work.
    Line(String),
    File {
        path: PathBuf,
        state: FileState,
        account: Vec<String>,
    },
    Done(Task, Result<Outcome>),
    /// The price of today so far.
    Today(Today),
    /// Whether the browser could be started.
    Opened(bool),
}

pub struct Worker {
    lanes: Vec<Sender<Task>>,
    news: Receiver<News>,
    /// For work that needs neither the database nor a turn.
    teller: Sender<News>,
}

impl Worker {
    pub fn start(database: &Path) -> Result<Self> {
        let (teller, news) = channel();
        let lanes = (0..LANES).map(|_| start_thread(database, teller.clone()));
        Ok(Self {
            lanes: lanes.collect::<Result<_>>()?,
            news,
            teller,
        })
    }

    /// A worker that does nothing. The other ends of its channels tell what it
    /// was asked to do, and stand in for its answers.
    #[cfg(test)]
    pub fn for_tests() -> (Self, Receiver<Task>, Sender<News>) {
        let (tasks, to_do) = channel();
        let (teller, news) = channel();
        let tell = teller.clone();
        let worker = Self {
            lanes: vec![tasks; LANES],
            news,
            teller,
        };
        (worker, to_do, tell)
    }

    pub fn give(&self, task: Task) -> Result<()> {
        let stopped = "the work in the background has stopped; please start StockStar again";
        let lane = &self.lanes[task.lane()];
        lane.send(task).ok().context(stopped)
    }

    pub fn news(&self) -> Option<News> {
        self.news.try_recv().ok()
    }

    /// Opens pages in the browser. That can take a while and does not have to
    /// wait for other work.
    pub fn open(&self, pages: Vec<(String, String)>) {
        let tell = self.teller.clone();
        thread::spawn(move || {
            let _ = tell.send(News::Opened(open_all(&pages)));
        });
    }
}

/// Starts a thread that does its tasks one after the other.
fn start_thread(database: &Path, tell: Sender<News>) -> Result<Sender<Task>> {
    let mut store = Store::open(database)?;
    let (tasks, to_do) = channel::<Task>();
    let work = move || {
        for task in to_do {
            let done = tell.send(News::Started(task.clone()));
            let result = work(&mut store, &task, &tell);
            // Nobody listens any more when the dashboard is closed.
            if done.and(tell.send(News::Done(task, result))).is_err() {
                break;
            }
        }
    };
    thread::Builder::new()
        .name("worker".to_owned())
        .spawn(work)
        .context("cannot start the work in the background")?;
    Ok(tasks)
}

fn work(store: &mut Store, task: &Task, tell: &Sender<News>) -> Result<Outcome> {
    let mut out = Lines {
        tell,
        rest: Vec::new(),
    };
    let now = Timestamp::now();
    match task {
        Task::Lists => {
            let sources = Sources::new()?;
            wait(async {
                shares::refresh(store, &sources.upstox, now, &mut out).await?;
                Ok(Outcome::Good)
            })
        }
        Task::Prices { shares, fast, .. } => {
            let mut sources = Sources::new()?;
            sources.twelvedata = sources.twelvedata.filter(|_| *fast);
            let shares = found(store, shares)?;
            let shares = &shares[..];
            let fetch = prices::fetch_prices(store, sources, shares, false, None, now, &mut out);
            wait(fetch)
        }
        Task::Results { shares, .. } => {
            let (sources, shares) = (Sources::new()?, found(store, shares)?);
            wait(results::fetch(store, &sources, &shares, now, &mut out))
        }
        Task::Compare { shares } => {
            let (sources, shares) = (Sources::new()?, found(store, shares)?);
            let compare = sync::compare_later(store, &sources.dolthub, &shares, &mut out);
            wait(compare)
        }
        Task::Today { share } => {
            let share = shares::resolve(store, share)?;
            let exchange = if share.venue.on_nse() {
                Exchange::Nse
            } else {
                Exchange::Bse
            };
            let isin = share.id.isin().context("the share has no ISIN")?;
            let today = to_india_time(now).date();
            wait(async {
                let bar = Upstox::new()?.today(exchange, &isin, today).await?;
                let share = share.id.clone();
                let at = Timestamp::now();
                tell.send(News::Today(Today { share, bar, at }))
                    .ok()
                    .context("the dashboard is closed")?;
                Ok(Outcome::Good)
            })
        }
        Task::Export { share } => {
            let args = ExportArgs {
                company: share.clone(),
                format: Vec::new(),
                to: None,
                basis: None,
                offline: true,
            };
            wait(export::run(store, None, args, now, &mut out))
        }
        Task::Connect(service, key) => {
            match service {
                Service::TwelveData => {
                    let twelvedata = TwelveData::new(key.clone())?;
                    wait(async {
                        twelvedata.try_key().await?;
                        Ok(Outcome::Good)
                    })?;
                }
                Service::Fincrux => {
                    let fincrux = Fincrux::new(key.clone())?;
                    wait(try_fincrux(store, &fincrux, now, &mut out))?;
                }
            }
            let file = KeyFile::of_user(*service).context("cannot find your data folder")?;
            file.write(key).with_context(|| {
                format!("{} accepts the key, but it cannot be saved", service.name())
            })?;
            Ok(Outcome::Good)
        }
        Task::Import { files } => {
            let mut outcome = Outcome::Good;
            for path in files {
                let (state, account) = import(store, path);
                if state == FileState::Failed {
                    outcome = Outcome::Problems;
                }
                let path = path.clone();
                let file = News::File {
                    path,
                    state,
                    account,
                };
                tell.send(file).ok().context("the dashboard is closed")?;
            }
            Ok(outcome)
        }
    }
}

fn found(store: &Store, names: &[String]) -> Result<Vec<Listing>> {
    let shares = names.iter().map(|name| shares::resolve(store, name));
    shares.collect()
}

/// Tries a key of Fincrux. There are only a few requests a day, so the question
/// is about a company whose results are needed anyway, once they are used.
async fn try_fincrux(
    store: &mut Store,
    fincrux: &Fincrux,
    now: Timestamp,
    out: &mut Lines<'_>,
) -> Result<Outcome> {
    let mut wanted = None;
    for company in store.watchlist()? {
        let share = shares::listing_of(store, &company)?;
        let state = results::from_service(store, &share, now)?;
        if results::USES_FINCRUX && matches!(state, FromService::Due | FromService::UsedUp(_)) {
            wanted = Some(share);
            break;
        }
    }
    // What the key before had left says nothing about this one.
    let before = store.paused_until(SourceKind::Fincrux, now)?;
    store.end_pause(SourceKind::Fincrux)?;
    let answer = match wanted {
        Some(share) => results::ask(store, fincrux, &share, now, out).await?,
        None => {
            let shares = store.listings(Market::India)?;
            let mut on_nse = shares.iter().filter(|share| share.venue.on_nse());
            let share = on_nse
                .next()
                .context("the list of shares in India is not there yet; try again in a minute")?;
            let answer = fincrux.results(share, Basis::Standalone).await;
            answer.map(drop)
        }
    };
    match answer {
        Ok(()) | Err(FincruxError::NoResults | FincruxError::UsedUp { .. }) => Ok(Outcome::Good),
        Err(error) => {
            if let Some(until) = before {
                store.pause(SourceKind::Fincrux, until)?;
            }
            Err(error.into())
        }
    }
}

fn import(store: &mut Store, path: &Path) -> (FileState, Vec<String>) {
    let mut account = Vec::new();
    let result = import_one(store, path, &ImportArgs::default(), &mut account);
    let account = String::from_utf8_lossy(&account);
    let mut account: Vec<String> = account.lines().map(clean_text).collect();
    let state = match result {
        Ok(Imported::Stored) => FileState::Stored,
        Ok(Imported::Known) => FileState::AlreadyStored,
        Err(error) => {
            account.push(clean_text(&format!("{error:#}")));
            if is_no_result(&error) {
                FileState::NoResults
            } else {
                FileState::Failed
            }
        }
    };
    (state, account)
}

/// Sends what a command writes, line by line.
struct Lines<'a> {
    tell: &'a Sender<News>,
    rest: Vec<u8>,
}

impl Write for Lines<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.rest.extend_from_slice(bytes);
        while let Some(end) = self.rest.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.rest.drain(..=end).collect();
            let line = clean_text(&String::from_utf8_lossy(&line));
            let sent = line.is_empty() || self.tell.send(News::Line(line)).is_ok();
            if !sent {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_arrives_line_by_line() {
        let (tell, news) = channel();
        let mut out = Lines {
            tell: &tell,
            rest: Vec::new(),
        };
        write!(out, "TATA").unwrap();
        assert!(news.try_recv().is_err());
        write!(out, "STEEL: 5 days\n\n  held\u{1b}[2J back\nrest").unwrap();
        let lines: Vec<String> = news
            .try_iter()
            .map(|news| match news {
                News::Line(line) => line,
                _ => panic!("only lines"),
            })
            .collect();
        assert_eq!(lines, ["TATASTEEL: 5 days", "held[2J back"]);
        drop(news);
        assert!(writeln!(out).is_err());
    }
}
