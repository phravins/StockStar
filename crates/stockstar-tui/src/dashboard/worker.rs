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
use stockstar_core::{Market, clean_text};
use stockstar_sources::upstox::{Token, TokenFile, Upstox};
use stockstar_store::Store;

use crate::{
    ExportArgs, ImportArgs, Outcome,
    commands::{
        export,
        import::{Imported, import_one, is_no_result},
        prices::{self, Sources},
        results::open_all,
        shares,
    },
    wait,
};

/// Work for a thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    /// Get the lists of shares if they are missing or old.
    Lists,
    /// Fetch the missing prices of these shares, and results from the SEC.
    Fetch {
        market: Market,
        shares: Vec<String>,
    },
    Import {
        files: Vec<PathBuf>,
    },
    /// Write the files of one company into the Downloads folder.
    Export {
        share: String,
    },
    /// Try a token of Upstox, and save it when it is accepted.
    Connect(Token),
}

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
    /// Whether the browser could be started.
    Opened(bool),
}

pub struct Worker {
    tasks: Sender<Task>,
    /// Prices from the United States take minutes, and nothing else is to wait
    /// for them.
    slow_tasks: Sender<Task>,
    news: Receiver<News>,
    /// For work that needs neither the database nor a turn.
    teller: Sender<News>,
}

impl Worker {
    pub fn start(database: &Path) -> Result<Self> {
        let (teller, news) = channel();
        Ok(Self {
            tasks: start_thread(database, teller.clone())?,
            slow_tasks: start_thread(database, teller.clone())?,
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
            slow_tasks: tasks.clone(),
            tasks,
            news,
            teller,
        };
        (worker, to_do, tell)
    }

    pub fn give(&self, task: Task) -> Result<()> {
        let stopped = "the work in the background has stopped; please start StockStar again";
        let tasks = match &task {
            Task::Fetch { market, .. } if *market == Market::UnitedStates => &self.slow_tasks,
            _ => &self.tasks,
        };
        tasks.send(task).ok().context(stopped)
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
        Task::Fetch { shares, .. } => {
            let fetch = prices::fetch(store, Sources::new()?, shares, false, None, now, &mut out);
            wait(fetch)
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
        Task::Connect(token) => {
            let upstox = Upstox::new()?.with_token(Some(token.clone()));
            wait(async {
                upstox.try_token().await?;
                Ok(Outcome::Good)
            })?;
            let file = TokenFile::of_user().context("cannot find your data folder")?;
            let saved = file.write(token);
            saved.context("Upstox accepts the token, but it cannot be saved")?;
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
