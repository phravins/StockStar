//! Works the dashboard with keys and the mouse and reads what it draws.

use std::sync::mpsc::Receiver;

use ratatui::{Terminal, backend::TestBackend};
use stockstar_core::{Market, Venue};

use super::*;
use crate::commands::rate::tests::{NOW, store_with_results, trade};

/// Windows of every shape: small, usual, large, wide and high.
const WINDOWS: [(u16, u16); 6] = [
    (64, 18),
    (80, 24),
    (100, 30),
    (200, 60),
    (300, 18),
    (64, 100),
];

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

    fn mouse(&mut self, kind: MouseEventKind, (column, row): (u16, u16)) -> &mut Self {
        self.app.point(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
        self
    }

    /// Where a text begins in a window of this size.
    #[track_caller]
    fn place(&mut self, text: &str, (width, height): (u16, u16)) -> (u16, u16) {
        let screen = self.size(width, height);
        let found = (0..).zip(screen.lines()).find_map(|(row, line)| {
            let before = &line[..line.find(text)?];
            Some((u16::try_from(before.chars().count()).unwrap(), row))
        });
        found.unwrap_or_else(|| panic!("no {text} in\n{screen}"))
    }

    /// Clicks on a text in a window of this size.
    #[track_caller]
    fn click_in(&mut self, text: &str, window: (u16, u16)) -> &mut Self {
        let place = self.place(text, window);
        self.mouse(MouseEventKind::Down(MouseButton::Left), place)
            .mouse(MouseEventKind::Up(MouseButton::Left), place)
    }

    #[track_caller]
    fn click(&mut self, text: &str) -> &mut Self {
        self.click_in(text, (130, 40))
    }

    fn wheel(&mut self, kind: MouseEventKind) -> &mut Self {
        self.mouse(kind, (20, 10))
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
        &["35%", "█", "Revenue +14.6%", "ROE 20.0%"],
    );
    has(&screen, &["10 of 11 measures"]);
    has(
        &desk.line("Left out: Cash behind the profit"),
        &["is not stored"],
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
    for (width, height) in WINDOWS {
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

#[test]
fn a_click_on_its_name_opens_a_screen() {
    let mut desk = Desk::rated();
    for window in WINDOWS {
        for (index, (screen, name)) in Screen::ALL.into_iter().enumerate() {
            // The number and the last letter belong to it as well.
            desk.click_in(&format!("{} {name}", index + 1), window);
            assert_eq!(desk.app.screen, screen, "{window:?}");
            desk.app.screen = Screen::Watchlist;
            let (column, row) = desk.place(name, window);
            let end = column + u16::try_from(name.len()).unwrap() - 1;
            desk.mouse(MouseEventKind::Down(MouseButton::Left), (end, row));
            assert_eq!(desk.app.screen, screen, "{window:?}");
        }
    }
    // Also while something is typed, where a digit would go into the field.
    desk.press("1/exam").click("2 Overview");
    has(&desk.screen(), &["Worth a closer look"]);
    desk.press("6f/some").click("1 Watchlist");
    has(&desk.screen(), &["/ exam"]);
    assert!(!desk.app.list.typing && desk.app.imports.typing.is_none());
}

#[test]
fn a_share_is_found_and_added_with_the_mouse() {
    let mut desk = Desk::rated();
    desk.click("click or press /").press("other");
    has(&desk.screen(), &["/ other", "OTHERCO"]);
    // One click picks it, and the second one adds it.
    desk.click("OTHERCO");
    assert_eq!(desk.asked(), []);
    desk.click("OTHERCO");
    let wanted = Task::Fetch {
        market: Market::India,
        shares: vec!["INE0OTHER012".into()],
    };
    assert_eq!(desk.asked(), [wanted]);
    has(&desk.line("OTHERCO"), &["No prices yet"]);
}

#[test]
fn a_row_is_picked_by_one_click_and_opened_by_two() {
    let mut desk = Desk::rated();
    desk.press("aother").key(KeyCode::Enter);
    for window in WINDOWS {
        for symbol in ["EXAMPLEIND", "OTHERCO"] {
            desk.app.clicks = Clicks::default();
            desk.click_in(symbol, window);
            assert_eq!(desk.app.screen, Screen::Watchlist);
            let picked = desk.app.list.picked_company().unwrap();
            assert_eq!(picked.symbol.as_deref(), Some(symbol), "{window:?}");
            desk.click_in(symbol, window);
            assert_eq!(desk.app.screen, Screen::Overview, "{window:?}");
            desk.press("1");
        }
    }
    // Two clicks on different rows open nothing, and neither do empty places.
    desk.click("EXAMPLEIND").click("OTHERCO");
    desk.click("How to read this").click("How to read this");
    assert_eq!(desk.app.screen, Screen::Watchlist);
}

#[test]
fn the_rows_of_filings_and_sources_are_picked() {
    let mut desk = Desk::rated();
    desk.press("4").click("31 Mar 2025");
    has(&desk.screen(), &["File Consolidated-2025-03-31.xml"]);
    desk.press("5");
    let row = desk.app.company.as_ref().unwrap().figures.len() - 1;
    desk.key(KeyCode::End).screen();
    assert_eq!(desk.app.sources.selected(), Some(row));
    // The list is scrolled now, and the header above the rows is none of them.
    let (column, header) = desk.place("Figure ", (130, 24));
    let first = desk.app.sources.offset();
    assert!(first > 0);
    let press = MouseEventKind::Down(MouseButton::Left);
    desk.mouse(press, (column, header));
    assert_eq!(desk.app.sources.selected(), Some(row));
    desk.mouse(press, (column, header + 1));
    assert_eq!(desk.app.sources.selected(), Some(first));
}

#[test]
fn a_click_on_a_key_at_the_bottom_is_that_key() {
    let mut desk = Desk::rated();
    desk.click("l messages");
    has(&desk.screen(), &["Messages", "Nothing has happened yet"]);
    // What lies under the messages cannot be clicked, but their key can.
    desk.click("Nothing has happened");
    has(&desk.screen(), &["Messages"]);
    desk.click("Esc close");
    assert!(desk.app.log_open.is_none());
    desk.click("Enter open");
    assert_eq!(desk.app.screen, Screen::Overview);
    desk.click("s sources");
    assert_eq!(desk.app.screen, Screen::Sources);
    // Of two keys the first letter is the one and the rest is the other.
    desk.click("↓ move").click("↓ move");
    assert_eq!(desk.app.sources.selected(), Some(2));
    desk.click("↑↓ move");
    assert_eq!(desk.app.sources.selected(), Some(1));
    for window in WINDOWS {
        desk.app.quit = false;
        desk.click_in("q quit", window);
        assert!(desk.app.quit, "{window:?}");
    }
}

#[test]
fn a_click_on_the_chart_points_at_that_day() {
    let mut desk = Desk::rated();
    desk.press("3m");
    let press = MouseEventKind::Down(MouseButton::Left);
    let drag = MouseEventKind::Drag(MouseButton::Left);
    let days = desk.app.company.as_ref().unwrap().bars.len();
    for window in WINDOWS {
        desk.size(window.0, window.1);
        let spots = (0..window.1).find_map(|row| {
            let mut columns = (0..window.0).filter_map(|column| desk.app.spots.at(column, row));
            columns.find(|(_, spot)| *spot == Spot::Chart)
        });
        let (chart, _) = spots.unwrap();
        desk.mouse(press, (chart.left(), chart.y));
        assert_eq!(desk.app.charts.cursor, Some(days - 1), "{window:?}");
        desk.mouse(drag, (chart.right() - 1, chart.y));
        assert_eq!(desk.app.charts.cursor, Some(0), "{window:?}");
        // Beyond the end it stays there, until the button is let go.
        desk.mouse(drag, (0, 0));
        assert_eq!(desk.app.charts.cursor, Some(days - 1));
        desk.mouse(MouseEventKind::Up(MouseButton::Left), (0, 0));
        desk.mouse(drag, (chart.right() - 1, chart.y));
        assert_eq!(desk.app.charts.cursor, Some(days - 1));
        // The upright line is drawn where the click was. The price never
        // changes here, so nothing else is in the top line of the chart.
        for part in 1..4 {
            let column = chart.x + chart.width * part / 4;
            desk.mouse(press, (column, chart.y));
            let screen = desk.size(window.0, window.1);
            let line = screen.lines().nth(usize::from(chart.y)).unwrap();
            let is_dots = |letter: char| ('\u{2801}'..='\u{28ff}').contains(&letter);
            let drawn = line.chars().position(is_dots);
            assert_eq!(drawn, Some(usize::from(column)), "{window:?}\n{screen}");
        }
    }
}

#[test]
fn the_wheel_moves_in_lists_messages_and_charts() {
    use MouseEventKind::{ScrollDown, ScrollUp};
    let mut desk = Desk::rated();
    desk.press("aother").key(KeyCode::Enter);
    let symbol = |desk: &Desk| desk.app.list.picked_company().unwrap().symbol.clone();
    desk.wheel(ScrollUp).wheel(ScrollUp);
    assert_eq!(symbol(&desk).as_deref(), Some("EXAMPLEIND"));
    // It does not change the company by accident.
    desk.press("2").wheel(ScrollDown);
    assert_eq!(symbol(&desk).as_deref(), Some("EXAMPLEIND"));
    desk.press("3").wheel(ScrollUp).wheel(ScrollUp);
    assert_eq!(desk.app.charts.cursor, Some(2));
    desk.wheel(ScrollDown);
    assert_eq!(desk.app.charts.cursor, Some(1));
    desk.press("5").screen();
    desk.wheel(ScrollDown);
    assert_eq!(desk.app.sources.selected(), Some(1));
    for number in 0..100 {
        desk.app.note(format!("line {number}"));
    }
    desk.press("l").screen();
    desk.wheel(ScrollUp);
    assert_eq!(desk.app.log_open, Some(WHEEL_LINES));
    desk.wheel(ScrollDown).wheel(ScrollDown);
    assert_eq!(desk.app.log_open, Some(0));
}

#[test]
fn moving_the_mouse_draws_nothing_anew() {
    let mut desk = Desk::rated();
    desk.screen();
    desk.app.changed = false;
    for kind in [
        MouseEventKind::Moved,
        MouseEventKind::Drag(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
        MouseEventKind::Down(MouseButton::Right),
    ] {
        desk.mouse(kind, (20, 1));
        assert!(!desk.app.changed, "{kind:?}");
    }
    // A window that is too small has nothing to click.
    desk.size(20, 5);
    desk.mouse(MouseEventKind::Down(MouseButton::Left), (3, 1));
    assert_eq!(desk.app.screen, Screen::Watchlist);
}

#[test]
fn a_file_is_imported_with_the_mouse() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["a.xml", "b.xml"] {
        std::fs::write(folder.path().join(name), "<x/>").unwrap();
    }
    let mut desk = Desk::rated();
    desk.press("6").click("Results files (XBRL) in this folder");
    desk.press(&folder.path().display().to_string());
    // A click into the field keeps what is typed.
    desk.click("Type a folder").click("Enter use");
    desk.click("b.xml");
    assert_eq!(desk.asked(), []);
    desk.click("b.xml ");
    let files = vec![folder.path().join("b.xml")];
    assert_eq!(desk.asked(), [Task::Import { files }]);
}

#[test]
fn a_token_is_pasted_tried_and_never_shown() {
    let mut desk = Desk::rated();
    desk.click("u connect Upstox");
    has(&desk.screen(), &["Connect Upstox", "No token is saved yet"]);
    // Letters go into the field, also those that are keys elsewhere.
    desk.press("quit-made.up1").key(KeyCode::Backspace);
    let screen = desk.screen();
    has(&screen, &["••••••••••••▏ 12 letters"]);
    assert!(!screen.contains("quit-made") && !desk.app.quit);
    desk.key(KeyCode::Enter);
    let token = Token::new("quit-made.up").unwrap();
    let task = Task::Connect(token);
    assert_eq!(desk.asked(), std::slice::from_ref(&task));
    desk.tell.send(News::Started(task.clone())).unwrap();
    has(&desk.screen(), &["Asking Upstox whether it accepts"]);
    let error = stockstar_sources::upstox::UpstoxError::BadToken;
    let refused = News::Done(task.clone(), Err(error.into()));
    desk.tell.send(refused).unwrap();
    has(&desk.screen(), &["Upstox does not accept the token"]);
    assert_eq!(desk.app.known, Known::None);
    desk.tell.send(News::Done(task, Ok(Outcome::Good))).unwrap();
    has(&desk.screen(), &["Accepted: Upstox is connected"]);
    desk.press("l");
    assert!(!desk.screen().contains("quit-made"));
    desk.key(KeyCode::Esc).press("u");
    has(&desk.screen(), &["A token is saved. A new one replaces it"]);
}

#[test]
fn the_field_for_a_token_fits_and_closes() {
    let mut desk = Desk::rated();
    for window in WINDOWS {
        desk.press("u").press(&"x".repeat(500));
        let screen = desk.size(window.0, window.1);
        has(
            &screen,
            &["Paste it here", "500 letters", "to Upstox only."],
        );
        // Nothing behind it can be clicked or moved.
        let picked = desk.app.list.picked_company().unwrap().share.clone();
        desk.click_in("Paste it here", window);
        desk.wheel(MouseEventKind::ScrollDown);
        assert_eq!(desk.app.list.picked_company().unwrap().share, picked);
        desk.click_in("Esc close", window);
        assert!(desk.app.connect.is_none(), "{window:?}");
    }
    desk.press("u").key(KeyCode::Enter);
    has(&desk.screen(), &["There is nothing in the field yet"]);
    desk.press("two words").key(KeyCode::Enter);
    has(&desk.screen(), &["That is no token"]);
    desk.click("2 Overview");
    assert!(desk.app.connect.is_none() && desk.asked().is_empty());
    assert_eq!(desk.app.screen, Screen::Overview);
}
