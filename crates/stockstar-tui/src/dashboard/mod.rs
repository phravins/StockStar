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
mod watchlist;
mod words;
mod worker;

use std::{
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use charts::Charts;
use company::Company;
use connect::{Connect, Known, Wish};
use imports::Imports;
use jiff::Timestamp;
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
use stockstar_core::{Basis, Listing, Market, ShareId};
use stockstar_sources::upstox::{Token, TokenFile};
use stockstar_store::{CompanySummary, Store};
use theme::{Tone, columns, keys};
use watchlist::{Picked, Watchlist};
use worker::{News, Task, Worker};

use crate::Outcome;

/// How long to wait for a key before looking for news from the worker.
const TICK: Duration = Duration::from_millis(100);
/// How often the list is read again while prices are coming in.
const REFRESH: Duration = Duration::from_secs(1);
/// How long a message hides what is being done.
const MESSAGE_STAYS: Duration = Duration::from_secs(5);
/// The smallest window that has room for every screen.
const SMALLEST: (u16, u16) = (64, 18);
/// How many lines of the messages are kept.
const MESSAGES: usize = 500;
/// How many lines of the messages the wheel moves at once.
const WHEEL_LINES: usize = 3;

const NOT_ADVICE: &str = "Stars come from fixed rules and are not investment advice.";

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
    app.known = match (Token::of_environment(), Token::of_user()) {
        (Some(_), _) => Known::Set,
        (None, Some(_)) => Known::Saved,
        (None, None) => Known::None,
    };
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
    /// The field for a token of Upstox, if it is open.
    connect: Option<Connect>,
    /// The token that is there already.
    known: Known,
    /// The last thing to know, in the bottom line, and since when.
    message: Option<(Tone, String, Instant)>,
    /// What the worker was asked and has not finished.
    asked: Vec<Task>,
    /// What it is doing now.
    doing: Vec<Task>,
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
    /// The chart that the pointer is being dragged along.
    dragged: Option<Rect>,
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
            known: Known::None,
            message: None,
            asked: Vec::new(),
            doing: Vec::new(),
            progress: None,
            log: Vec::new(),
            log_open: None,
            refresh_at: None,
            spots: Spots::default(),
            clicks: Clicks::default(),
            dragged: None,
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

    fn fetch(&mut self, shares: &[ShareId]) -> Result<()> {
        for market in [Market::India, Market::UnitedStates] {
            let shares = shares.iter().filter(|share| share.market() == market);
            let shares: Vec<String> = shares.map(ShareId::to_string).collect();
            if !shares.is_empty() {
                self.ask(Task::Fetch { market, shares })?;
            }
        }
        Ok(())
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
            let share = company.summary.share.clone();
            self.open(&share)?;
        }
        Ok(())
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
                self.refresh()?;
                self.tell_result(&task, result);
                let is_start = matches!(task, Task::Lists | Task::Import { .. });
                if is_start && !self.offline {
                    let behind = self.list.behind(&self.store, (self.now)())?;
                    self.fetch(&behind)?;
                }
            }
        }
        Ok(())
    }

    /// What a task does, for the bottom line.
    fn words(&self, task: &Task) -> String {
        match task {
            Task::Lists => "Looking for new shares on the exchanges".to_owned(),
            Task::Fetch { shares, .. } if shares.len() == 1 => {
                format!("Fetching the data of {}", self.name_of(&shares[0]))
            }
            Task::Fetch { shares, .. } => {
                format!("Fetching the prices of {} companies", shares.len())
            }
            Task::Import { files } if files.len() == 1 => "Reading the file".to_owned(),
            Task::Import { files } => format!("Reading {} files", files.len()),
            Task::Export { share } => format!("Writing the files of {}", self.name_of(share)),
            Task::Connect(_) => "Asking Upstox whether it accepts the token".to_owned(),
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
            (Task::Lists, _) => return,
            (Task::Connect(_), _) => {
                if self.known == Known::None {
                    self.known = Known::Saved;
                }
                let text = "Accepted: Upstox is connected, and the token is saved";
                (Tone::Good, text.to_owned())
            }
            (Task::Fetch { shares, .. }, true) => {
                let of = match &shares[..] {
                    [share] => format!(" of {}", self.name_of(share)),
                    _ => String::new(),
                };
                (Tone::Good, format!("The prices{of} are up to date"))
            }
            (Task::Fetch { .. }, false) => {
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
                let Some(chart) = self.dragged else {
                    return;
                };
                self.point_at_day(mouse.column, chart);
                Ok(())
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.dragged = None;
                return;
            }
            MouseEventKind::ScrollUp => self.turn_wheel(KeyCode::Up),
            MouseEventKind::ScrollDown => self.turn_wheel(KeyCode::Down),
            _ => return,
        };
        self.changed = true;
        if let Err(error) = result {
            self.say(Tone::Bad, format!("{error:#}"));
        }
    }

    fn click(&mut self, column: u16, row: u16) -> Result<()> {
        self.dragged = None;
        let Some((area, spot)) = self.spots.at(column, row) else {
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
                self.dragged = Some(area);
                self.point_at_day(column, area);
            }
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

    fn point_at_day(&mut self, column: u16, chart: Rect) {
        if let Some(company) = &self.company
            && self.screen == Screen::Charts
        {
            self.charts.point_at(column, chart, company);
        }
    }

    /// Moves in a list or in the messages. On a chart, up is back in time.
    fn turn_wheel(&mut self, key: KeyCode) -> Result<()> {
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
            (Screen::Charts, KeyCode::Up) => self.act_on_company(KeyCode::Left)?,
            (Screen::Charts, _) => self.act_on_company(KeyCode::Right)?,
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
            KeyCode::Char('u') => self.connect = Some(Connect::default()),
            KeyCode::Char(digit @ '1'..='6') => {
                self.go(Screen::Watchlist.step(digit as usize - '1' as usize))?;
            }
            KeyCode::Tab => self.go(self.screen.step(1))?,
            KeyCode::BackTab => self.go(self.screen.step(Screen::ALL.len() - 1))?,
            KeyCode::Esc if self.screen == Screen::Watchlist => {
                self.list.search("", &self.store)?
            }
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
            Wish::OpenPage => {
                let page = ("Upstox".to_owned(), connect::PAGE.to_owned());
                self.worker.open(vec![page]);
            }
            Wish::Try(token) => {
                self.connect = None;
                self.message = None;
                self.ask(Task::Connect(token))?;
            }
            Wish::Forget => {
                self.connect = None;
                if self.known == Known::Saved {
                    if let Some(file) = TokenFile::of_user() {
                        file.remove().context("cannot remove the saved token")?;
                    }
                    self.known = Known::None;
                    self.say(Tone::Neutral, "The saved token is removed");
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
        self.charts.cursor = None;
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
        let spots = &mut self.spots;
        match self.screen {
            Screen::Watchlist => self.list.draw(frame, body, spots),
            Screen::Import => self.imports.draw(frame, body, spots),
            screen => match &self.company {
                Some(company) => match screen {
                    Screen::Overview => overview::draw(frame, body, company),
                    Screen::Charts => self.charts.draw(frame, body, company, spots),
                    Screen::Filings => {
                        filings::draw(frame, body, company, &mut self.filings, spots);
                    }
                    _ => sources::draw(frame, body, company, &mut self.sources, spots),
                },
                None => draw_nothing(frame, body),
            },
        }
        self.draw_keys(frame, indent(hints));
        let status = indent(status);
        frame.render_widget(theme::fit(self.status(), status.width), status);
        if let Some(connect) = &self.connect {
            self.spots.add(body, Spot::Cover);
            connect.draw(frame, body, self.known);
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
            _ if self.connect.is_some() => match self.known {
                Known::Saved => &[
                    ("Enter", "try and save"),
                    ("Tab", "open the page"),
                    ("Del", "remove the saved one"),
                    ("Esc", "close"),
                ],
                _ => &[
                    ("Enter", "try and save"),
                    ("Tab", "open the page"),
                    ("Esc", "close"),
                ],
            },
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
                ("u", "connect Upstox"),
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
                ("Esc", "watchlist"),
                ("q", "quit"),
            ],
            Screen::Charts => &[
                ("y", "one year"),
                ("t", "three years"),
                ("m", "maximum"),
                ("←→", "move along the chart"),
                ("↑↓", "other company"),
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

/// Moves the picked row of a table with `count` rows.
fn step_in(table: &mut TableState, key: KeyCode, count: usize) {
    let now = table.selected().unwrap_or(0);
    let last = count.saturating_sub(1);
    let next = match key {
        KeyCode::Up | KeyCode::Char('k') => now.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => (now + 1).min(last),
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
