//! Works the dashboard with keys and reads what it draws.

use std::sync::mpsc::Receiver;

use ratatui::{Terminal, backend::TestBackend};
use stockstar_core::{Market, Venue};

use super::*;
use crate::commands::rate::tests::{NOW, store_with_results, trade};

struct Desk {
    app: App,
    /// What the worker was asked to do.
    tasks: Receiver<Task>,
    tell: std::sync::mpsc::Sender<News>,
}

fn now() -> Timestamp {
    NOW.parse().unwrap()
}

fn listing(id: &str, symbol: &str, name: &str, venue: Venue) -> Listing {
    Listing {
        id: id.parse().unwrap(),
        symbol: symbol.into(),
        name: name.into(),
        venue,
        small: false,
        bse_code: None,
        cik: None,
    }
}

impl Desk {
    fn new(mut store: Store) -> Self {
        let example = listing(
            "INE0SYNTH010",
            "EXAMPLEIND",
            "EXAMPLE INDUSTRIES LIMITED",
            Venue::NseAndBse,
        );
        let other = listing(
            "INE0OTHER012",
            "OTHERCO",
            "OTHER COMPANY LIMITED",
            Venue::Nse,
        );
        let there = listing("US:EXMP", "EXMP", "EXAMPLE CORP", Venue::Nasdaq);
        store
            .save_listings(Market::India, &[example, other], now())
            .unwrap();
        store
            .save_listings(Market::UnitedStates, &[there], now())
            .unwrap();
        let (worker, tasks, tell) = Worker::for_tests();
        let app = App::new(store, worker, now, false).unwrap();
        Self { app, tasks, tell }
    }

    /// A company with three years of results and two years of prices.
    fn rated() -> Self {
        let mut store = store_with_results(460);
        trade(&mut store);
        Self::new(store)
    }

    fn press(&mut self, keys: &str) -> &mut Self {
        for key in keys.chars() {
            self.key(KeyCode::Char(key));
        }
        self
    }

    fn key(&mut self, key: KeyCode) -> &mut Self {
        self.app.press(key.into());
        self
    }

    fn size(&mut self, width: u16, height: u16) -> String {
        while self.app.work_on().unwrap() {}
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| self.app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let letters: Vec<&str> = buffer.content.iter().map(|cell| cell.symbol()).collect();
        let lines = letters.chunks(usize::from(width));
        let lines = lines.map(|line| line.concat().trim_end().to_owned());
        lines.collect::<Vec<_>>().join("\n")
    }

    fn screen(&mut self) -> String {
        self.size(130, 40)
    }

    /// The one line of the screen that holds a text.
    #[track_caller]
    fn line(&mut self, text: &str) -> String {
        let screen = self.screen();
        let found = screen.lines().find(|line| line.contains(text));
        found
            .unwrap_or_else(|| panic!("no {text} in\n{screen}"))
            .to_owned()
    }

    fn asked(&self) -> Vec<Task> {
        self.tasks.try_iter().collect()
    }
}

#[track_caller]
fn has(line: &str, texts: &[&str]) {
    for text in texts {
        assert!(line.contains(text), "no {text} in\n{line}");
    }
}

#[test]
fn the_watchlist_shows_stars_prices_and_dates() {
    let mut desk = Desk::rated();
    let line = desk.line("EXAMPLEIND");
    has(
        &line,
        &[
            "Example Industries ",
            "★★★★☆",
            "₹100.00",
            "22 Dec 2026",
            "Mar 2026",
        ],
    );
    // The results to September are due and not there.
    has(&line, &["● STALE: new data due"]);
    has(&desk.screen(), &["★ StockStar", "1 Watchlist", "6 Import"]);
}

#[test]
fn no_rating_is_shown_and_none_is_guessed() {
    let mut desk = Desk::new(store_with_results(460));
    has(&desk.line("EXAMPLEIND"), &["No rating", "● No prices yet"]);
    desk.key(KeyCode::Enter);
    let screen = desk.screen();
    has(
        &screen,
        &["Why there is no rating", "No daily prices are stored"],
    );
    has(&screen, &["Missing results: September 2026", "4,600"]);
    assert!(!screen.contains('★') || screen.matches('★').count() == 1);
}

#[test]
fn a_loss_is_named() {
    let mut store = store_with_results(-100);
    trade(&mut store);
    let mut desk = Desk::new(store);
    desk.press("2");
    let screen = desk.screen();
    has(
        &screen,
        &["★★☆☆☆", "ended with a loss", "1 loss in 3 years"],
    );
    desk.press("3");
    has(&desk.line("FY26  "), &["-100 loss"]);
}

#[test]
fn the_overview_explains_the_stars() {
    let mut desk = Desk::rated();
    desk.key(KeyCode::Enter);
    let screen = desk.screen();
    has(
        &screen,
        &[
            "Example Industries Limited",
            "Worth a closer look",
            "Not investment advice",
        ],
    );
    has(
        &desk.line("Performance"),
        &["35%", "█", "Revenue +15.0%", "ROE 20.0%"],
    );
    has(&desk.line("Valuation"), &["20%", "P/E", "P/B"]);
    has(&desk.line("Profit grew"), &["+ "]);
}

#[test]
fn the_charts_follow_the_pointer() {
    let mut desk = Desk::rated();
    desk.press("3");
    let screen = desk.screen();
    has(
        &screen,
        &[
            "EXAMPLEIND  ₹100.00  22 Dec 2026",
            "200-day average",
            "worst 0.0%",
            "4,600",
            "Dec 2024",
        ],
    );
    desk.key(KeyCode::Left).key(KeyCode::Left);
    has(&desk.screen(), &["18 Dec 2026", "200-day average ₹100.00"]);
    desk.key(KeyCode::Right).key(KeyCode::Right);
    has(&desk.screen(), &["22 Dec 2026"]);
    desk.key(KeyCode::Home);
    has(&desk.screen(), &["23 Dec 2024"]);
    // A shorter range moves the pointer to its first day.
    desk.press("y");
    has(&desk.screen(), &["22 Dec 2025  "]);
}

#[test]
fn filings_and_sources_name_the_file() {
    let mut desk = Desk::rated();
    desk.press("4");
    let screen = desk.screen();
    has(&screen, &["✗ Quarter to 30 September 2026", "missing"]);
    has(
        &screen,
        &[
            "✓ Quarter to 31 March 2026",
            "File Consolidated-2026-03-31.xml",
        ],
    );
    desk.key(KeyCode::Down);
    has(&desk.screen(), &["File Consolidated-2025-03-31.xml"]);
    desk.press("5");
    let screen = desk.screen();
    has(
        &screen,
        &[
            "● flagged",
            "Freshness",
            "Upstox: 522 days",
            "SHA-256 Consolidated 2026-03-31",
        ],
    );
    // Trouble stands above what is fine.
    assert!(screen.find("● flagged") < screen.find("● passed"));
}

#[test]
fn a_search_finds_shares_and_adds_them() {
    let mut desk = Desk::rated();
    desk.press("/exam");
    let screen = desk.screen();
    has(
        &screen,
        &[
            "/ exam",
            "Other shares",
            "EXAMPLE CORP",
            "US:EXMP",
            "Nasdaq",
        ],
    );
    assert!(!screen.contains("OTHERCO"));
    // Letters go into the field, also those that are keys elsewhere.
    desk.key(KeyCode::Esc).press("aother quality");
    has(
        &desk.screen(),
        &["/ other quality", "No other share matches"],
    );
    for _ in 0.." quality".len() {
        desk.key(KeyCode::Backspace);
    }
    desk.key(KeyCode::Enter);
    let wanted = Task::Fetch {
        market: Market::India,
        shares: vec!["INE0OTHER012".into()],
    };
    assert_eq!(desk.asked(), [wanted]);
    has(&desk.line("OTHERCO"), &["No prices yet"]);
    // It is picked, so the next key is about it.
    desk.press("d");
    let screen = desk.screen();
    has(&screen, &["is off the watchlist", "EXAMPLEIND"]);
    assert!(!screen.contains("OTHERCO"));
}

#[test]
fn an_empty_watchlist_says_what_to_do() {
    let mut desk = Desk::new(Store::open_in_memory().unwrap());
    has(
        &desk.screen(),
        &["Your watchlist is empty", "add a company"],
    );
    has(
        &desk.line("█████   ▄█"),
        &["▀██▄▄▄▄    ██████", "▀█████████████▀"],
    );
    // No screen fails without a company.
    for key in ["2", "3", "4", "5", "o", "e", "r", "b", "s", "n"] {
        desk.press(key);
        has(&desk.screen(), &["No company yet"]);
    }
    desk.press("1rd");
    desk.key(KeyCode::Enter)
        .key(KeyCode::Down)
        .key(KeyCode::End);
    has(&desk.screen(), &["Your watchlist is empty"]);
    assert_eq!(desk.asked(), []);
}

#[test]
fn work_in_the_background_is_reported() {
    let mut desk = Desk::rated();
    desk.press("r");
    let tasks = desk.asked();
    assert_eq!(tasks.len(), 1);
    let task = &tasks[0];
    desk.tell.send(News::Started(task.clone())).unwrap();
    desk.tell.send(News::Line("one line".into())).unwrap();
    has(
        &desk.screen(),
        &["Fetching the data of Example Industries Limited  one line"],
    );
    let failed = anyhow::anyhow!("no connection");
    desk.tell
        .send(News::Done(task.clone(), Err(failed)))
        .unwrap();
    let screen = desk.screen();
    has(&screen, &["no connection"]);
    assert!(!screen.contains("Fetching"));
    desk.press("l");
    has(&desk.screen(), &["Messages", "one line", "↑↓ scroll"]);
    // The same work is not asked for twice, but again after it ended.
    desk.key(KeyCode::Esc).press("rr");
    assert_eq!(desk.asked(), tasks);
    has(&desk.screen(), &["This is already being done"]);
    desk.press("l");
    // Any other key closes the messages and does nothing else.
    desk.press("q");
    assert!(!desk.app.quit && !desk.screen().contains("Messages"));
    desk.press("2e");
    let share = "INE0SYNTH010".to_owned();
    assert_eq!(desk.asked(), [Task::Export { share }]);
}

#[test]
fn files_are_imported_one_by_one_or_all() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["a.xml", "b.xml", "c.txt"] {
        std::fs::write(folder.path().join(name), "<x/>").unwrap();
    }
    let mut desk = Desk::rated();
    desk.press("6f").press(&folder.path().display().to_string());
    desk.key(KeyCode::Enter);
    let screen = desk.screen();
    has(&screen, &["2 files", "a.xml", "b.xml"]);
    assert!(!screen.contains("c.txt"));
    let (a, b) = (folder.path().join("a.xml"), folder.path().join("b.xml"));
    desk.key(KeyCode::Down).key(KeyCode::Enter);
    let files = vec![b.clone()];
    assert_eq!(desk.asked(), [Task::Import { files }]);
    let result = News::File {
        path: b.clone(),
        state: worker::FileState::Failed,
        account: vec!["why it failed".into()],
    };
    desk.tell.send(result).unwrap();
    let screen = desk.screen();
    has(&screen, &["● FAILED", "● not read yet", "why it failed"]);
    desk.press("i");
    let task = Task::Import { files: vec![a, b] };
    assert_eq!(desk.asked(), std::slice::from_ref(&task));
    let result = News::File {
        path: folder.path().join("a.xml"),
        state: worker::FileState::Stored,
        account: Vec::new(),
    };
    desk.tell.send(result).unwrap();
    desk.tell.send(News::Done(task, Ok(Outcome::Good))).unwrap();
    has(&desk.screen(), &["Files: 1 imported"]);
    desk.press("f/there/is/none").key(KeyCode::Enter);
    has(&desk.screen(), &["cannot read /there/is/none"]);
}

#[test]
fn every_screen_fits_every_window() {
    let mut desk = Desk::rated();
    for (width, height) in [
        (64, 18),
        (80, 24),
        (100, 30),
        (200, 60),
        (300, 18),
        (64, 100),
    ] {
        for key in ["/e", "2", "3", "4", "5", "6"] {
            desk.key(KeyCode::Esc);
            desk.press(key);
            let screen = desk.size(width, height);
            has(&screen, &["1 Watchlist", "6 Import"]);
            // The way out is always named.
            assert!(screen.contains("q quit") || screen.contains("Esc "));
        }
        desk.key(KeyCode::Esc);
    }
    for (width, height) in [(63, 40), (100, 17), (1, 1), (10, 3)] {
        desk.size(width, height);
    }
    has(&desk.size(63, 40), &["The window is too small: 63 x 40"]);
}

#[test]
fn tab_goes_round_and_control_c_leaves() {
    let mut desk = Desk::rated();
    for _ in Screen::ALL {
        desk.key(KeyCode::Tab);
    }
    assert_eq!(desk.app.screen, Screen::Watchlist);
    desk.key(KeyCode::BackTab);
    assert_eq!(desk.app.screen, Screen::Import);
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.screen, Screen::Watchlist);
    desk.press("/");
    let leave = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    desk.app.press(leave);
    assert!(desk.app.quit);
}

#[test]
fn prices_are_fetched_market_by_market_after_the_lists() {
    let mut desk = Desk::rated();
    desk.press("aexample corp").key(KeyCode::Enter);
    let there = Task::Fetch {
        market: Market::UnitedStates,
        shares: vec!["US:EXMP".into()],
    };
    assert_eq!(desk.asked(), std::slice::from_ref(&there));
    has(
        &desk.line("EXMP"),
        &["EXAMPLE CORP", "No rating", "No prices yet"],
    );
    // The prices of the first company are complete.
    let done = News::Done(there.clone(), Ok(Outcome::Good));
    desk.tell.send(done).unwrap();
    has(
        &desk.screen(),
        &["The prices of EXAMPLE CORP are up to date"],
    );
    let lists = News::Done(Task::Lists, Ok(Outcome::Good));
    desk.tell.send(lists).unwrap();
    desk.screen();
    assert_eq!(desk.asked(), [there]);
    desk.press("r");
    let here = Task::Fetch {
        market: Market::India,
        shares: vec!["INE0SYNTH010".into()],
    };
    assert_eq!(desk.asked(), [here]);
}
