//! The dashboard: the full-screen interface with the watchlist, the rating,
//! the charts and the sources of a company.
//!
//! The screens read the local database only. What needs the network or takes
//! time is done by the [`worker`] in the background.

mod charts;
mod company;
mod connect;
mod filings;
mod imports;
mod mouse;
mod overview;
mod sources;
#[cfg(test)]
mod tests;
mod theme;
mod today;
mod watchlist;
mod words;
mod worker;

use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use charts::Charts;
use company::Company;
use connect::{Connect, Known, KnownKeys, Wish};
use imports::Imports;
use jiff::{Timestamp, civil::Date};
use mouse::{Capture, Clicks, Spot, Spots};
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{
        self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    },
    layout::{Constraint, Layout, Margin, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, TableState, Wrap},
};
use stockstar_core::{Basis, DailyBar, Listing, Market, ShareId, to_india_time};
use stockstar_sources::key::{KeyFile, Service};
use stockstar_store::{CompanySummary, Store};
use theme::{Tone, columns, keys};
use today::Today;
use watchlist::{Behind, Picked, Watchlist};
use worker::{News, Task, Worker};

use crate::{
    Outcome,
    commands::{results, shares::listing_of},
    sync,
};

/// How long to wait for a key before looking for news from the worker.
const TICK: Duration = Duration::from_millis(100);
/// How often the list is read again while prices are coming in.
const REFRESH: Duration = Duration::from_secs(1);
/// How long a message hides what is being done.
const MESSAGE_STAYS: Duration = Duration::from_secs(5);
/// How long the red notice stays in front of a company with stars.
const NOTICE_STAYS: Duration = Duration::from_secs(10);
/// How often to look for days and results that are new.
const LOOK_AGAIN: Duration = Duration::from_secs(60 * 60);
/// How long a company is open before today's price is asked for, so that
/// walking through the list asks for nothing.
const SETTLED: Duration = Duration::from_millis(400);
/// The smallest window that has room for every screen.
const SMALLEST: (u16, u16) = (64, 18);
/// How many lines of the messages are kept.
const MESSAGES: usize = 500;
/// How many lines of the messages the wheel moves at once.
const WHEEL_LINES: usize = 3;

const NOT_ADVICE: &str = "Stars come from fixed rules and are not investment advice.";
const DOUBLE_CHECK: &str = "Double-check before you invest.";
const WHY_CHECK: &str = "Stars come from fixed rules and can be wrong. Compare the figures with \
                         the company's report.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Watchlist,
    Overview,
    Charts,
    Filings,
    Sources,
    Import,
}

impl Screen {
    const ALL: [(Self, &str); 6] = [
        (Self::Watchlist, "Watchlist"),
        (Self::Overview, "Overview"),
        (Self::Charts, "Charts"),
        (Self::Filings, "Filings"),
        (Self::Sources, "Sources"),
        (Self::Import, "Import"),
    ];

    /// The screen that is so many steps to the right.
    fn step(self, steps: usize) -> Self {
        let index = Self::ALL.iter().position(|(screen, _)| *screen == self);
        Self::ALL[(index.unwrap_or(0) + steps) % Self::ALL.len()].0
    }

    fn is_about_a_company(self) -> bool {
        !matches!(self, Self::Watchlist | Self::Import)
    }
}

/// Opens the dashboard and stays until the user leaves it.
pub fn run(database: &Path, offline: bool) -> Result<()> {
    let store = Store::open(database)?;
    let mut app = App::new(store, Worker::start(database)?, Timestamp::now, offline)?;
    app.known = KnownKeys::of_user();
    app.on_hold = !results::USES_FINCRUX;
    if !offline {
        app.ask(Task::Lists)?;
    }
    let mut terminal = ratatui::try_init().context("cannot draw in this terminal")?;
    let capture = Capture::start();
    let result = app.run(&mut terminal);
    drop(capture);
    ratatui::restore();
    result
}

/// Something that is fetched without being asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Want {
    Prices,
    Results,
    Comparison,
}

struct App {
    store: Store,
    worker: Worker,
    now: fn() -> Timestamp,
    screen: Screen,
    list: Watchlist,
    company: Option<Company>,
    /// The basis that the user asked for.
    basis: Option<Basis>,
    charts: Charts,
    filings: TableState,
    sources: TableState,
    imports: Imports,
    /// The fields for the keys to services, if they are open.
    connect: Option<Connect>,
    /// The keys that are there already.
    known: KnownKeys,
    /// Whether results from Fincrux are not used yet, with or without a key.
    on_hold: bool,
    /// The price of today so far of the company that is open.
    today: Option<Today>,
    /// For which share it was asked last, and when.
    today_asked: Option<(ShareId, Instant)>,
    /// Since when the company is open.
    opened_at: Instant,
    /// Since when the red notice stands in front of it.
    notice: Option<Instant>,
    notice_stays: Duration,
    /// The last thing to know, in the bottom line, and since when.
    message: Option<(Tone, String, Instant)>,
    /// What the worker was asked and has not finished.
    asked: Vec<Task>,
    /// What it is doing now.
    doing: Vec<Task>,
    /// What was fetched without being asked for, and for which day, so that
    /// every hour asks for new days only.
    tried: HashSet<(Want, ShareId, Date)>,
    /// When to look for new days and results again.
    look_at: Instant,
    /// How far it is.
    progress: Option<String>,
    log: Vec<String>,
    /// How far the messages are scrolled back, if they are open.
    log_open: Option<usize>,
    /// When the list is to be read again, because the worker stored something.
    refresh_at: Option<Instant>,
    /// What the mouse can click on the screen as it was drawn last.
    spots: Spots,
    clicks: Clicks,
    /// Fetch only what the user asks for.
    offline: bool,
    changed: bool,
    quit: bool,
}

impl App {
    fn new(store: Store, worker: Worker, now: fn() -> Timestamp, offline: bool) -> Result<Self> {
        let list = Watchlist::load(&store)?;
        Ok(Self {
            store,
            worker,
            now,
            screen: Screen::Watchlist,
            list,
            company: None,
            basis: None,
            charts: Charts::default(),
            filings: TableState::default(),
            sources: TableState::default(),
            imports: Imports::default(),
            connect: None,
            known: KnownKeys::default(),
            on_hold: false,
            today: None,
            today_asked: None,
            opened_at: Instant::now(),
            notice: None,
            notice_stays: NOTICE_STAYS,
            message: None,
            asked: Vec::new(),
            doing: Vec::new(),
            tried: HashSet::new(),
            look_at: Instant::now() + LOOK_AGAIN,
            progress: None,
            log: Vec::new(),
            log_open: None,
            refresh_at: None,
            spots: Spots::default(),
            clicks: Clicks::default(),
            offline,
            changed: true,
            quit: false,
        })
    }

    /// Gives the worker a task, unless it already has the same one.
    fn ask(&mut self, task: Task) -> Result<()> {
        if self.asked.contains(&task) {
            self.say(Tone::Neutral, "This is already being done");
            return Ok(());
        }
        self.asked.push(task.clone());
        self.worker.give(task)
    }

    /// Fetches the prices and the results of these shares, side by side.
    fn fetch(&mut self, shares: &[ShareId]) -> Result<()> {
        let prices = self.price_tasks(shares);
        let mut due = Vec::new();
        for share in shares {
            // The few requests for results in India go only where something new
            // can be.
            if share.market() == Market::UnitedStates || self.has_results_due(share)? {
                due.push(share.clone());
            }
        }
        for task in prices.into_iter().chain(result_tasks(&due)) {
            self.ask(task)?;
        }
        Ok(())
    }

    fn price_tasks(&self, shares: &[ShareId]) -> Vec<Task> {
        let has_key = self.known.has(Service::TwelveData);
        let tasks = by_market(shares).into_iter();
        let tasks = tasks.map(|(market, shares)| Task::Prices {
            market,
            shares,
            fast: has_key && market == Market::UnitedStates,
        });
        tasks.collect()
    }

    fn asks_fincrux(&self) -> bool {
        self.known.has(Service::Fincrux) && !self.on_hold
    }

    fn has_results_due(&self, share: &ShareId) -> Result<bool> {
        let Some(company) = self.store.find_companies(share.as_str())?.pop() else {
            return Ok(false);
        };
        let listing = listing_of(&self.store, &company)?;
        results::is_due(&self.store, &listing, self.asks_fincrux(), (self.now)())
    }

    /// Fetches what is new since the last time: at the start, every hour, and
    /// after a new key.
    fn fetch_missing(&mut self) -> Result<()> {
        let now = (self.now)();
        let asks_fincrux = self.asks_fincrux();
        let Behind {
            mut prices,
            mut results,
            mut comparisons,
        } = self.list.behind(&self.store, asks_fincrux, now)?;
        let last = |share: &ShareId| sync::last_complete_day(share.market(), now);
        let today = to_india_time(now).date();
        let tried = &mut self.tried;
        prices.retain(|share| tried.insert((Want::Prices, share.clone(), last(share))));
        results.retain(|share| tried.insert((Want::Results, share.clone(), today)));
        comparisons.retain(|share| tried.insert((Want::Comparison, share.clone(), last(share))));
        let mut tasks = self.price_tasks(&prices);
        tasks.extend(result_tasks(&results));
        if !comparisons.is_empty() {
            let shares = comparisons.iter().map(ShareId::to_string).collect();
            tasks.push(Task::Compare { shares });
        }
        for task in tasks {
            if !self.asked.contains(&task) {
                self.ask(task)?;
            }
        }
        Ok(())
    }

    /// What did not work is tried again in an hour.
    fn forget_trying(&mut self, task: &Task) {
        let (want, shares) = match task {
            Task::Prices { shares, .. } => (Want::Prices, shares),
            Task::Results { shares, .. } => (Want::Results, shares),
            Task::Compare { shares } => (Want::Comparison, shares),
            _ => return,
        };
        self.tried.retain(|(other, share, _)| {
            *other != want || !shares.iter().any(|name| name == share.as_str())
        });
    }

    /// Asks for the price of today so far of the company on the screen, about
    /// once a minute while the market is open.
    fn ask_for_today(&mut self) -> Result<()> {
        let Some(company) = &self.company else {
            return Ok(());
        };
        let share = &company.summary.share;
        let is_shown = self.screen.is_about_a_company() && self.opened_at.elapsed() > SETTLED;
        if self.offline || !is_shown || share.market() != Market::India {
            return Ok(());
        }
        let before = self.today.as_ref().filter(|today| today.share == *share);
        let Some(wait) = today::wait((self.now)(), before) else {
            return Ok(());
        };
        let wait = wait.max(today::EVERY);
        let asked = self.today_asked.as_ref();
        if asked.is_some_and(|(asked, at)| asked == share && at.elapsed() < wait) {
            return Ok(());
        }
        self.today_asked = Some((share.clone(), Instant::now()));
        let share = share.to_string();
        self.worker.give(Task::Today { share })
    }

    /// Whether the worker was asked for prices or results of a share.
    fn is_coming(&self, want: Want, share: &ShareId) -> bool {
        self.asked.iter().any(|task| {
            let shares = match (want, task) {
                (Want::Prices, Task::Prices { shares, .. })
                | (Want::Results, Task::Results { shares, .. }) => shares,
                _ => return false,
            };
            shares.iter().any(|name| name == share.as_str())
        })
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            if std::mem::take(&mut self.changed) {
                terminal.draw(|frame| self.draw(frame))?;
            }
            let has_more = self.work_on()?;
            let mut wait = if has_more { Duration::ZERO } else { TICK };
            while !self.quit && event::poll(wait)? {
                wait = Duration::ZERO;
                match event::read()? {
                    // Windows also reports when a key is let go.
                    Event::Key(key) if key.kind != KeyEventKind::Release => self.press(key),
                    Event::Mouse(mouse) => self.point(mouse),
                    Event::Resize(..) => self.changed = true,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Takes in the news and rates a few companies, but never for long. Tells
    /// whether there is more to do.
    fn work_on(&mut self) -> Result<bool> {
        while let Some(news) = self.worker.news() {
            self.changed = true;
            self.hear(news)?;
        }
        if self.refresh_at.is_some_and(|at| Instant::now() >= at) {
            self.refresh()?;
        }
        let since = self.message.as_ref().map(|(.., since)| since.elapsed());
        if !self.doing.is_empty() && since.is_some_and(|time| time > MESSAGE_STAYS) {
            self.message = None;
            self.changed = true;
        }
        if self
            .notice
            .is_some_and(|since| since.elapsed() >= self.notice_stays)
        {
            self.notice = None;
            self.changed = true;
        }
        if !self.offline && Instant::now() >= self.look_at {
            self.look_at = Instant::now() + LOOK_AGAIN;
            if !self.asked.contains(&Task::Lists) {
                self.ask(Task::Lists)?;
            }
        }
        self.ask_for_today()?;
        let rated = self.list.work_out(&self.store, (self.now)())?;
        self.changed |= rated;
        Ok(rated)
    }

    /// Reads everything again from the database.
    fn refresh(&mut self) -> Result<()> {
        self.refresh_at = None;
        self.changed = true;
        self.list.reload(&self.store)?;
        if let Some(company) = &self.company {
            let (share, had_stars) = (company.summary.share.clone(), company.has_stars());
            self.open(&share)?;
            if !had_stars && self.screen.is_about_a_company() {
                self.warn();
            }
        }
        Ok(())
    }

    /// Puts the red notice in front of a company with stars.
    fn warn(&mut self) {
        let has_stars = self.company.as_ref().is_some_and(Company::has_stars);
        let is_wanted = has_stars && !self.notice_stays.is_zero();
        self.notice = is_wanted.then(Instant::now);
    }

    fn open(&mut self, share: &ShareId) -> Result<()> {
        let summary = self.store.find_companies(share.as_str())?.pop();
        let load =
            |summary: CompanySummary| Company::load(&self.store, summary, self.basis, (self.now)());
        self.company = summary.map(load).transpose()?;
        Ok(())
    }

    fn say(&mut self, tone: Tone, text: impl Into<String>) {
        self.message = Some((tone, text.into(), Instant::now()));
    }

    fn note(&mut self, line: String) {
        if self.log.len() == MESSAGES {
            self.log.remove(0);
        }
        self.log.push(line);
    }

    fn hear(&mut self, news: News) -> Result<()> {
        match news {
            News::Started(task) | News::Done(task, _) if task.is_silent() => {}
            News::Today(today) => self.today = Some(today),
            News::Started(task) => self.doing.push(task),
            News::Line(line) => {
                self.progress = Some(line.clone());
                self.note(line);
                self.refresh_at.get_or_insert(Instant::now() + REFRESH);
            }
            News::File {
                path,
                state,
                account,
            } => self.imports.hear(&path, state, account),
            News::Opened(true) => self.say(Tone::Good, "The page is open in your browser"),
            News::Opened(false) => {
                let pages = self.company.iter().flat_map(|company| &company.pages);
                let pages: Vec<String> = pages.map(|(_, page)| page.clone()).collect();
                for page in pages {
                    self.note(page);
                }
                let text = "The browser could not be started; press l for the address";
                self.say(Tone::Middling, text);
            }
            News::Done(task, result) => {
                // It may have been about this task and not about another one.
                self.progress = None;
                self.doing.retain(|other| *other != task);
                self.asked.retain(|other| *other != task);
                if !matches!(result, Ok(Outcome::Good)) {
                    self.forget_trying(&task);
                }
                let has_worked = result.is_ok();
                self.refresh()?;
                self.tell_result(&task, result);
                let brings_work = match task {
                    Task::Lists | Task::Import { .. } => true,
                    // Its prices wait for a second opinion now.
                    Task::Prices { fast, .. } => fast && has_worked,
                    Task::Connect(..) => has_worked,
                    _ => false,
                };
                if matches!(task, Task::Connect(..)) {
                    self.tried.clear();
                }
                if brings_work && !self.offline {
                    self.fetch_missing()?;
                }
            }
        }
        Ok(())
    }

    /// What a task does, for the bottom line.
    fn words(&self, task: &Task) -> String {
        match task {
            Task::Lists => "Looking for new shares on the exchanges".to_owned(),
            Task::Prices { shares, .. } => format!("Fetching the prices of {}", self.names(shares)),
            Task::Results { shares, .. } => {
                format!("Fetching the results of {}", self.names(shares))
            }
            Task::Compare { .. } => "Comparing prices with DoltHub".to_owned(),
            Task::Today { .. } => "Asking for the price of today".to_owned(),
            Task::Import { files } if files.len() == 1 => "Reading the file".to_owned(),
            Task::Import { files } => format!("Reading {} files", files.len()),
            Task::Export { share } => format!("Writing the files of {}", self.name_of(share)),
            Task::Connect(service, _) => {
                format!("Asking {} whether it accepts the key", service.name())
            }
        }
    }

    fn tell_result(&mut self, task: &Task, result: Result<Outcome>) {
        let good = match &result {
            Ok(outcome) => *outcome == Outcome::Good,
            Err(error) => {
                let error = format!("{error:#}");
                self.note(error.clone());
                self.say(Tone::Bad, error);
                return;
            }
        };
        let (tone, text) = match (task, good) {
            (Task::Lists | Task::Compare { .. } | Task::Today { .. }, _) => return,
            (Task::Connect(service, _), _) => {
                if !self.known.has(*service) {
                    self.known.set(*service, Known::Saved);
                }
                let name = service.name();
                let text = format!("Accepted: {name} is connected, and the key is saved");
                (Tone::Good, text)
            }
            (Task::Prices { shares, .. }, true) => {
                let names = self.names(shares);
                (Tone::Good, format!("The prices of {names} are up to date"))
            }
            (Task::Results { shares, .. }, true) => {
                let names = self.names(shares);
                (Tone::Good, format!("The results of {names} are up to date"))
            }
            (Task::Prices { .. } | Task::Results { .. }, false) => {
                let text = "Some data could not be fetched; press l to see why";
                (Tone::Middling, text.to_owned())
            }
            (Task::Import { .. }, _) => self.imports.summary(),
            (Task::Export { .. }, _) => {
                let folder = crate::commands::import::downloads();
                let folder = folder.map_or("Downloads".to_owned(), |f| f.display().to_string());
                (
                    Tone::Good,
                    format!("PDF, Excel and CSV files are in {folder}"),
                )
            }
        };
        self.say(tone, text);
    }

    /// The name of one company, or how many there are.
    fn names(&self, shares: &[String]) -> String {
        match shares {
            [share] => self.name_of(share),
            _ => format!("{} companies", shares.len()),
        }
    }

    fn name_of(&self, share: &str) -> String {
        let found = self.store.find_companies(share).unwrap_or_default().pop();
        found.map_or_else(|| share.to_owned(), |company| company.name)
    }

    /// Acts on a key. A failure is shown and does not end the dashboard.
    fn press(&mut self, key: KeyEvent) {
        self.changed = true;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit |= key.code == KeyCode::Char('c');
            return;
        }
        // These would do something that nobody expects of closing a notice.
        let only_closes = matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' '));
        if self.notice.take().is_some() && only_closes {
            return;
        }
        if let Err(error) = self.act_on(key.code) {
            self.say(Tone::Bad, format!("{error:#}"));
        }
    }

    /// Acts on the mouse. Most terminals also tell each of its movements, and
    /// those change nothing.
    fn point(&mut self, mouse: MouseEvent) {
        let result = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.click(mouse.column, mouse.row),
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(company) = &self.company else {
                    return;
                };
                if !self.charts.drag(mouse.column, company) {
                    return;
                }
                Ok(())
            }
            MouseEventKind::Down(MouseButton::Right) => {
                let had_notice = self.notice.take().is_some();
                let spot = self.spots.at(mouse.column, mouse.row);
                let is_chart = spot.is_some_and(|(_, spot)| spot == Spot::Chart);
                if is_chart && !had_notice {
                    self.charts.measure_from(mouse.column);
                } else if !had_notice {
                    return;
                }
                Ok(())
            }
            MouseEventKind::Drag(MouseButton::Right) => {
                if !self.charts.measure_to(mouse.column) {
                    return;
                }
                Ok(())
            }
            MouseEventKind::Up(_) => {
                self.charts.release();
                return;
            }
            MouseEventKind::ScrollUp => self.turn_wheel(KeyCode::Up, mouse),
            MouseEventKind::ScrollDown => self.turn_wheel(KeyCode::Down, mouse),
            _ => return,
        };
        self.changed = true;
        if let Err(error) = result {
            self.say(Tone::Bad, format!("{error:#}"));
        }
    }

    fn click(&mut self, column: u16, row: u16) -> Result<()> {
        self.notice = None;
        let Some((_, spot)) = self.spots.at(column, row) else {
            return Ok(());
        };
        match spot {
            Spot::Screen(screen) => {
                self.log_open = None;
                self.stop_typing();
                self.go(screen)?;
            }
            Spot::Key(key) => self.act_on(key)?,
            Spot::Search => self.list.typing = true,
            Spot::Field(row) => {
                if let Some(connect) = &mut self.connect {
                    connect.pick(row);
                }
            }
            Spot::Page(row) => {
                if let Some(connect) = &mut self.connect {
                    connect.pick(row);
                    self.fulfil(Wish::OpenPage(Service::ALL[row]))?;
                }
            }
            Spot::Folder if self.imports.typing.is_none() => {
                self.act_on(KeyCode::Char('f'))?;
            }
            Spot::Row(row) => {
                self.stop_typing();
                match self.screen {
                    Screen::Filings => self.filings.select(Some(row)),
                    Screen::Sources => self.sources.select(Some(row)),
                    Screen::Import => self.imports.pick_row(row),
                    _ => self.list.pick_row(row),
                }
                let has_more = matches!(self.screen, Screen::Watchlist | Screen::Import);
                if self.clicks.is_double(self.screen, row) && has_more {
                    self.act_on(KeyCode::Enter)?;
                }
            }
            Spot::Chart => {
                if let Some(company) = &self.company {
                    self.charts.press(column, company);
                }
            }
            Spot::Range(range) => self.charts.show(range),
            Spot::Folder | Spot::Cover => {}
        }
        Ok(())
    }

    /// The keys are for the lists again. What was searched for stays.
    fn stop_typing(&mut self) {
        self.list.typing = false;
        self.imports.typing = None;
        self.connect = None;
    }

    /// Moves in a list or in the messages. On a chart, up comes closer.
    fn turn_wheel(&mut self, key: KeyCode, mouse: MouseEvent) -> Result<()> {
        if self.log_open.is_some() {
            for _ in 0..WHEEL_LINES {
                self.act_on(key)?;
            }
            return Ok(());
        }
        if self.connect.is_some() {
            return Ok(());
        }
        match (self.screen, key) {
            (Screen::Watchlist, _) => self.list.step(key),
            // Here the keys go to another company, which nobody expects of it.
            (Screen::Overview, _) => {}
            (Screen::Charts, _) => {
                let spot = self.spots.at(mouse.column, mouse.row);
                let is_there = spot.is_some_and(|(_, spot)| spot == Spot::Chart);
                let column = is_there.then_some(mouse.column);
                if let Some(company) = &self.company {
                    self.charts.zoom(key == KeyCode::Up, column, company);
                }
            }
            (Screen::Filings | Screen::Sources, _) => self.act_on_company(key)?,
            (Screen::Import, _) => {
                self.imports.act_on(key);
            }
        }
        Ok(())
    }

    fn act_on(&mut self, key: KeyCode) -> Result<()> {
        if let Some(back) = self.log_open {
            match key {
                KeyCode::Up | KeyCode::Char('k') => self.log_open = Some(back + 1),
                KeyCode::PageUp => self.log_open = Some(back + 10),
                KeyCode::Down | KeyCode::Char('j') => self.log_open = Some(back.saturating_sub(1)),
                KeyCode::PageDown => self.log_open = Some(back.saturating_sub(10)),
                _ => self.log_open = None,
            }
            return Ok(());
        }
        if let Some(connect) = &mut self.connect {
            let wish = connect.act_on(key);
            return self.fulfil(wish);
        }
        if self.screen == Screen::Watchlist && self.list.typing {
            return self.type_search(key);
        }
        if self.screen == Screen::Import && self.imports.type_path(key) {
            return Ok(());
        }
        match key {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('l') => self.log_open = Some(0),
            KeyCode::Char('k') => self.connect = Some(Connect::default()),
            KeyCode::Char(digit @ '1'..='6') => {
                self.go(Screen::Watchlist.step(digit as usize - '1' as usize))?;
            }
            KeyCode::Tab => self.go(self.screen.step(1))?,
            KeyCode::BackTab => self.go(self.screen.step(Screen::ALL.len() - 1))?,
            KeyCode::Esc if self.screen == Screen::Watchlist => {
                self.list.search("", &self.store)?
            }
            // First the cross-hair goes, and then the chart.
            KeyCode::Esc if self.screen == Screen::Charts && self.charts.clear() => {}
            KeyCode::Esc => self.go(Screen::Watchlist)?,
            _ => match self.screen {
                Screen::Watchlist => self.act_on_list(key)?,
                Screen::Import => {
                    if let Some(files) = self.imports.act_on(key) {
                        self.ask(Task::Import { files })?;
                    }
                }
                _ => self.act_on_company(key)?,
            },
        }
        Ok(())
    }

    fn fulfil(&mut self, wish: Wish) -> Result<()> {
        match wish {
            Wish::Nothing => {}
            Wish::Close => self.connect = None,
            Wish::OpenPage(service) => {
                let page = (service.name().to_owned(), service.page().to_owned());
                self.worker.open(vec![page]);
            }
            Wish::Try(service, key) => {
                self.connect = None;
                self.message = None;
                self.ask(Task::Connect(service, key))?;
            }
            Wish::Forget(service) => {
                if self.known.get(service) == Known::Saved {
                    self.connect = None;
                    if let Some(file) = KeyFile::of_user(service) {
                        file.remove().context("cannot remove the saved key")?;
                    }
                    self.known.set(service, Known::None);
                    let text = format!("The saved key of {} is removed", service.name());
                    self.say(Tone::Neutral, text);
                }
            }
        }
        Ok(())
    }

    /// Shows a screen, with the picked company if the screen is about one.
    fn go(&mut self, screen: Screen) -> Result<()> {
        if screen.is_about_a_company() {
            let picked = self.list.picked_company().map(|c| c.share.clone());
            let shown = self.company.as_ref().map(|c| &c.summary.share);
            if picked.as_ref() != shown {
                self.basis = None;
                self.show_from_start();
                match picked {
                    Some(share) => self.open(&share)?,
                    None => self.company = None,
                }
                self.opened_at = Instant::now();
                self.warn();
            } else if self.screen == Screen::Watchlist {
                self.warn();
            }
        }
        if screen == Screen::Import {
            self.imports.read_folder(false);
        }
        self.screen = screen;
        Ok(())
    }

    /// Another company starts at the top of every table.
    fn show_from_start(&mut self) {
        self.charts.start_anew();
        self.filings = TableState::default();
        self.sources = TableState::default();
    }

    fn act_on_list(&mut self, key: KeyCode) -> Result<()> {
        match key {
            KeyCode::Char('/' | 'a') => self.list.typing = true,
            KeyCode::Enter => self.choose()?,
            KeyCode::Char('d') | KeyCode::Delete => {
                if let Some(company) = self.list.picked_company().cloned() {
                    self.store.unwatch(&company.share)?;
                    self.list.reload(&self.store)?;
                    let text = format!(
                        "{} is off the watchlist. Its data stays stored; press a to add it again",
                        company.name
                    );
                    self.say(Tone::Neutral, text);
                }
            }
            KeyCode::Char('r') => {
                let shares = self.list.shares();
                if shares.is_empty() {
                    self.say(
                        Tone::Neutral,
                        "Nothing to fetch yet: press a to add a company",
                    );
                }
                self.fetch(&shares)?;
            }
            _ => self.list.step(key),
        }
        Ok(())
    }

    fn type_search(&mut self, key: KeyCode) -> Result<()> {
        let mut text = self.list.query.clone();
        match key {
            KeyCode::Char(letter) => text.push(letter),
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Esc => {
                self.list.typing = false;
                text.clear();
            }
            KeyCode::Enter => return self.choose(),
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown => {
                self.list.step(key);
                return Ok(());
            }
            KeyCode::Tab => {
                self.list.typing = false;
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.list.search(&text, &self.store)
    }

    /// Opens the picked company, or puts the picked share on the watchlist.
    fn choose(&mut self) -> Result<()> {
        match self.list.picked() {
            Some(Picked::Company) => {
                self.list.typing = false;
                self.go(Screen::Overview)
            }
            Some(Picked::Share(share)) => {
                let share = share.clone();
                self.add(&share)
            }
            None => Ok(()),
        }
    }

    fn add(&mut self, share: &Listing) -> Result<()> {
        self.store.add_companies(std::slice::from_ref(share))?;
        self.store.watch(&share.id)?;
        self.list.typing = false;
        self.list.search("", &self.store)?;
        self.list.reload(&self.store)?;
        self.list.pick(&share.id);
        self.fetch(std::slice::from_ref(&share.id))?;
        self.say(Tone::Good, format!("{} is on the watchlist", share.name));
        Ok(())
    }

    fn act_on_company(&mut self, key: KeyCode) -> Result<()> {
        let is_table = matches!(self.screen, Screen::Filings | Screen::Sources);
        let other = match key {
            KeyCode::Up | KeyCode::Down if !is_table => key,
            KeyCode::Char('p') => KeyCode::Up,
            KeyCode::Char('n') => KeyCode::Down,
            _ => KeyCode::Null,
        };
        if other != KeyCode::Null {
            self.list.step(other);
            return self.go(self.screen);
        }
        let Some(company) = &self.company else {
            return Ok(());
        };
        let share = company.summary.share.clone();
        match (self.screen, key) {
            (_, KeyCode::Char('r')) => self.fetch(&[share])?,
            (_, KeyCode::Char('e')) => self.ask(Task::Export {
                share: share.to_string(),
            })?,
            (_, KeyCode::Char('b')) => self.switch_basis(&share)?,
            (Screen::Overview | Screen::Filings, KeyCode::Char('o')) => {
                if company.pages.is_empty() {
                    self.say(Tone::Neutral, "No results are missing");
                } else {
                    self.worker.open(company.pages.clone());
                }
            }
            (Screen::Overview, KeyCode::Char('s')) => self.screen = Screen::Sources,
            (Screen::Charts, _) => self.charts.act_on(key, company),
            (Screen::Filings, _) => {
                step_in(&mut self.filings, key, company.filings.len());
            }
            (Screen::Sources, _) => {
                step_in(&mut self.sources, key, company.figures.len());
            }
            _ => {}
        }
        Ok(())
    }

    fn switch_basis(&mut self, share: &ShareId) -> Result<()> {
        let Some(company) = self.company.as_ref().filter(|c| c.has_other_basis) else {
            self.say(Tone::Neutral, "Results are stored on one basis only");
            return Ok(());
        };
        let other = match company.basis {
            Some(Basis::Standalone) => Basis::Consolidated,
            _ => Basis::Standalone,
        };
        self.basis = Some(other);
        self.show_from_start();
        self.open(share)?;
        self.say(Tone::Neutral, format!("{other} figures"));
        Ok(())
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        self.spots.clear();
        frame.render_widget(Block::new().style(theme::page()), area);
        if area.width < SMALLEST.0 || area.height < SMALLEST.1 {
            let text = format!(
                "The window is too small: {} x {}, and at least {} x {} are needed. q leaves.",
                area.width, area.height, SMALLEST.0, SMALLEST.1
            );
            frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
            return;
        }
        let is_roomy = area.height >= 30;
        let gap = Constraint::Length(u16::from(is_roomy));
        let side = if area.width >= 100 { 2 } else { 1 };
        let line = Constraint::Length(1);
        let [_, header, _, body, hints, status] =
            Layout::vertical([gap, line, gap, Constraint::Fill(1), line, line])
                .areas(area.inner(Margin::new(side, 0)));
        self.draw_header(frame, header);
        let beyond = self.company.as_ref().map(|company| {
            let share = &company.summary.share;
            let last = company.bars.last().map(|bar| bar.day);
            let today = self.today.as_ref();
            Beyond {
                prices_coming: self.is_coming(Want::Prices, share),
                results_coming: self.is_coming(Want::Results, share),
                has_key: self.known.has(Service::Fincrux),
                on_hold: self.on_hold,
                today: today
                    .and_then(|today| today.after(share, last))
                    .map(|(bar, at)| (bar.clone(), at)),
            }
        });
        let beyond = beyond.unwrap_or_default();
        self.list.coming = self
            .asked
            .iter()
            .filter_map(Task::of_prices)
            .flatten()
            .collect();
        let spots = &mut self.spots;
        match self.screen {
            Screen::Watchlist => self.list.draw(frame, body, spots),
            Screen::Import => self.imports.draw(frame, body, spots),
            screen => match &self.company {
                Some(company) => match screen {
                    Screen::Overview => overview::draw(frame, body, company, &beyond),
                    Screen::Charts => self.charts.draw(frame, body, company, &beyond, spots),
                    Screen::Filings => {
                        filings::draw(frame, body, company, &beyond, &mut self.filings, spots);
                    }
                    _ => sources::draw(frame, body, company, &mut self.sources, spots),
                },
                None => draw_nothing(frame, body),
            },
        }
        self.draw_keys(frame, indent(hints));
        let status = indent(status);
        frame.render_widget(theme::fit(self.status(), status.width), status);
        if self.notice.is_some() && self.screen.is_about_a_company() {
            let area = draw_notice(frame, body);
            self.spots.add(area, Spot::Cover);
        }
        if let Some(connect) = &self.connect {
            self.spots.add(body, Spot::Cover);
            connect.draw(frame, body, self.known, self.on_hold, &mut self.spots);
        }
        if let Some(back) = self.log_open {
            self.spots.add(body, Spot::Cover);
            self.draw_log(frame, body, back);
        }
    }

    fn draw_keys(&mut self, frame: &mut Frame, area: Rect) {
        let (line, places) = keys(self.keys(), area.width);
        frame.render_widget(line, area);
        for (columns, name) in places {
            self.spots.add_keys(columns, area, name);
        }
    }

    fn draw_header(&mut self, frame: &mut Frame, area: Rect) {
        let gap = if area.width >= 92 { "   " } else { " " };
        let mut line = Line::default();
        // Without it the names of all screens still fit into a narrow window.
        if area.width >= 76 {
            line.push_span(Span::styled(" ★ StockStar ", theme::badge()));
        }
        for (index, (screen, name)) in Screen::ALL.iter().enumerate() {
            if index > 0 || area.width >= 76 {
                line.push_span(gap);
            }
            let number = format!("{} ", index + 1);
            let start = columns(&line);
            if *screen == self.screen {
                line.push_span(Span::styled(number, theme::blue()).bold());
                line.push_span(Span::from(*name).bold().underlined());
            } else {
                line.push_span(Span::styled(format!("{number}{name}"), theme::quiet()));
            }
            let name = Rect {
                x: area.x + start,
                width: columns(&line) - start,
                ..area
            };
            self.spots
                .add(name.intersection(area), Spot::Screen(*screen));
        }
        frame.render_widget(line, area);
    }

    fn keys(&self) -> &'static [(&'static str, &'static str)] {
        match self.screen {
            _ if self.log_open.is_some() => &[("↑↓", "scroll"), ("Esc", "close")],
            _ if self.connect.is_some() => &[
                ("Enter", "try and save"),
                ("Tab", "open the page"),
                ("↑↓", "other key"),
                ("Del", "remove the saved one"),
                ("Esc", "close"),
            ],
            Screen::Watchlist if self.list.typing => &[
                ("↑↓", "move"),
                ("Enter", "open or add"),
                ("Esc", "end the search"),
            ],
            Screen::Watchlist => &[
                ("/", "search"),
                ("↑↓", "move"),
                ("Enter", "open"),
                ("a", "add"),
                ("d", "remove"),
                ("r", "fetch"),
                ("k", "keys"),
                ("l", "messages"),
                ("q", "quit"),
            ],
            Screen::Overview => &[
                ("↑↓", "other company"),
                ("Tab", "next screen"),
                ("s", "sources"),
                ("e", "PDF, Excel, CSV"),
                ("r", "fetch"),
                ("b", "basis"),
                ("k", "keys"),
                ("Esc", "watchlist"),
                ("q", "quit"),
            ],
            Screen::Charts => &[
                ("←→", "day"),
                ("+-", "zoom"),
                ("[]", "range"),
                ("x", "measure"),
                ("↑↓", "other company"),
                ("r", "fetch"),
                ("Esc", "watchlist"),
                ("q", "quit"),
            ],
            Screen::Filings => &[
                ("↑↓", "move"),
                ("o", "open the page with missing results"),
                ("n", "next company"),
                ("Esc", "watchlist"),
                ("q", "quit"),
            ],
            Screen::Sources => &[
                ("↑↓", "move"),
                ("b", "standalone or consolidated"),
                ("n", "next company"),
                ("Esc", "watchlist"),
                ("q", "quit"),
            ],
            Screen::Import if self.imports.typing.is_some() => &[("Enter", "use"), ("Esc", "back")],
            Screen::Import => &[
                ("↑↓", "move"),
                ("Enter", "import this file"),
                ("i", "import all"),
                ("f", "other folder"),
                ("r", "look again"),
                ("Esc", "watchlist"),
                ("q", "quit"),
            ],
        }
    }

    fn status(&self) -> Line<'_> {
        match &self.message {
            Some((tone, text, _)) => Line::styled(text.as_str(), tone.style()),
            None if !self.doing.is_empty() => {
                let doing: Vec<String> = self.doing.iter().map(|task| self.words(task)).collect();
                let mut line = Line::from(Span::styled(doing.join(" · "), theme::gold()).bold());
                if let Some(progress) = &self.progress {
                    line.push_span(Span::styled(format!("  {progress}"), theme::quiet()));
                }
                line
            }
            None => Line::styled(NOT_ADVICE, theme::quiet()),
        }
    }

    fn draw_log(&mut self, frame: &mut Frame, area: Rect, back: usize) {
        let block = theme::panel(theme::heading("Messages"));
        let inner = block.inner(area);
        frame.render_widget(Clear, area);
        frame.render_widget(block.style(theme::page()), area);
        if self.log.is_empty() {
            frame.render_widget(
                Line::styled("Nothing has happened yet", theme::quiet()),
                inner,
            );
            return;
        }
        let room = usize::from(inner.height);
        let back = back.min(self.log.len().saturating_sub(room));
        self.log_open = Some(back);
        let end = self.log.len() - back;
        let lines = &self.log[end.saturating_sub(room)..end];
        let lines: Vec<Line> = lines.iter().map(|line| line.as_str().into()).collect();
        frame.render_widget(Paragraph::new(lines), inner);
    }
}

/// What is known about the open company besides what is stored.
#[derive(Default)]
struct Beyond {
    /// Whether they are being fetched.
    prices_coming: bool,
    results_coming: bool,
    /// Whether there is a key for the results of companies in India.
    has_key: bool,
    /// Whether they are not used yet, with or without a key.
    on_hold: bool,
    /// The price of today so far, and from when it is.
    today: Option<(DailyBar, Timestamp)>,
}

/// The shares of each market that has any.
fn by_market(shares: &[ShareId]) -> Vec<(Market, Vec<String>)> {
    let markets = [Market::India, Market::UnitedStates].into_iter();
    let shares = markets.map(|market| {
        let shares = shares.iter().filter(|share| share.market() == market);
        (market, shares.map(ShareId::to_string).collect())
    });
    shares
        .filter(|(_, shares): &(_, Vec<String>)| !shares.is_empty())
        .collect()
}

fn result_tasks(shares: &[ShareId]) -> impl Iterator<Item = Task> {
    let shares = by_market(shares).into_iter();
    shares.map(|(market, shares)| Task::Results { market, shares })
}

/// The red notice in front of a company with stars. Gives its place.
fn draw_notice(frame: &mut Frame, body: Rect) -> Rect {
    let width = body.width.saturating_sub(4).min(74);
    let height = 7;
    let area = Rect {
        x: body.x + (body.width - width) / 2,
        y: body.y + body.height.saturating_sub(height) / 2,
        width,
        height,
    };
    let red = Tone::Bad.style();
    let lines = vec![
        Line::styled(DOUBLE_CHECK, red).bold(),
        Line::from(WHY_CHECK),
        Line::styled("Any key or click closes this.", theme::quiet()),
    ];
    let block = theme::panel(Line::styled("Notice", red).bold()).border_style(red);
    frame.render_widget(Clear, area);
    let text = Paragraph::new(lines).wrap(Wrap { trim: true });
    frame.render_widget(text.block(block.style(theme::page())), area);
    area
}

/// Moves the picked row of a table with `count` rows.
fn step_in(table: &mut TableState, key: KeyCode, count: usize) {
    let now = table.selected().unwrap_or(0);
    let last = count.saturating_sub(1);
    let next = match key {
        KeyCode::Up => now.saturating_sub(1),
        KeyCode::Down => (now + 1).min(last),
        KeyCode::PageUp => now.saturating_sub(10),
        KeyCode::PageDown => (now + 10).min(last),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => now,
    };
    table.select((count > 0).then_some(next));
}

/// In line with the text inside the panels.
fn indent(area: Rect) -> Rect {
    Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    }
}

fn draw_nothing(frame: &mut Frame, area: Rect) {
    let block = theme::panel(theme::heading("No company yet"));
    let text = "Press 1 for the watchlist, and there a to add a company.";
    frame.render_widget(Paragraph::new(text).block(block), area);
}
