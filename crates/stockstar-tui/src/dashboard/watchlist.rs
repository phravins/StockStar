//! The first screen: the companies that the user follows, and the search for
//! more of them.

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use anyhow::Result;
use jiff::{Timestamp, civil::Date};
use ratatui::{
    Frame,
    crossterm::event::KeyCode,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState, Wrap},
};
use stockstar_core::{
    Listing, Market, ShareId,
    rating::{Assessment, CheckKind, CheckState, Verdict},
};
use stockstar_store::{CompanySummary, Store};

use super::{
    mouse::{Spot, Spots, below_header},
    step_in,
    theme::{self, Tone, heading, panel},
};
use crate::{
    commands::{
        rate::{is_from_service, measures, rate},
        results,
        shares::listing_of,
    },
    format::{price, sign},
    logo,
    sync::{self, is_stale},
};

/// How long to work on ratings before the keys get their turn.
const TURN: Duration = Duration::from_millis(25);
/// How many shares of the exchanges a search shows.
const MOST_FOUND: usize = 50;

pub struct Watchlist {
    entries: Vec<Entry>,
    /// Whether the keys go into the search field.
    pub typing: bool,
    pub query: String,
    /// The shares whose prices are being fetched.
    pub coming: HashSet<String>,
    /// The places in `entries` that match the search.
    shown: Vec<usize>,
    /// Shares that match and are not on the watchlist.
    others: Vec<Listing>,
    /// The picked row, counting the shown entries first and then the others.
    row: usize,
    table: TableState,
    others_table: TableState,
}

struct Entry {
    company: CompanySummary,
    facts: Option<Facts>,
    /// Whether the facts are from before the last change of the database.
    is_old: bool,
}

/// What a row says about a company, worked out from the stored data.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Facts {
    stars: Option<u8>,
    close: Option<(String, Date)>,
    /// The last day of the latest results.
    results_to: Option<Date>,
    tone: Tone,
    note: String,
}

/// The companies on the list for which something new can be fetched.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Behind {
    /// Those that lack the prices of days that are over.
    pub prices: Vec<ShareId>,
    pub results: Vec<ShareId>,
    /// Those whose prices wait for a second opinion.
    pub comparisons: Vec<ShareId>,
}

pub enum Picked<'a> {
    Company,
    /// A share that is not on the watchlist.
    Share(&'a Listing),
}

impl Watchlist {
    pub fn load(store: &Store) -> Result<Self> {
        let mut list = Self {
            entries: Vec::new(),
            typing: false,
            query: String::new(),
            coming: HashSet::new(),
            shown: Vec::new(),
            others: Vec::new(),
            row: 0,
            table: TableState::default(),
            others_table: TableState::default(),
        };
        list.reload(store)?;
        Ok(list)
    }

    /// Reads the list again. What was known about a company stays on the screen
    /// until it is worked out anew.
    pub fn reload(&mut self, store: &Store) -> Result<()> {
        let picked = self.picked_company().map(|company| company.share.clone());
        let mut before = std::mem::take(&mut self.entries);
        for company in store.watchlist()? {
            let known = before.iter().position(|e| e.company.share == company.share);
            self.entries.push(Entry {
                facts: known.and_then(|place| before.swap_remove(place).facts),
                company,
                is_old: true,
            });
        }
        let row = self.row;
        let query = self.query.clone();
        self.search(&query, store)?;
        self.row = row.min(self.rows().saturating_sub(1));
        if let Some(share) = picked {
            self.pick(&share);
        }
        Ok(())
    }

    /// Shows the companies that match every word, and other shares that do.
    pub fn search(&mut self, text: &str, store: &Store) -> Result<()> {
        text.clone_into(&mut self.query);
        let wanted = text.to_uppercase();
        let matches = |entry: &Entry| {
            let company = &entry.company;
            let name = company.name.to_uppercase();
            let symbol = company.symbol.as_deref().unwrap_or_default();
            wanted.split_whitespace().all(|word| {
                name.contains(word) || symbol.contains(word) || company.share.as_str() == word
            })
        };
        let entries = self.entries.iter().enumerate();
        self.shown = entries
            .filter(|(_, entry)| matches(entry))
            .map(|(place, _)| place)
            .collect();
        self.others = match wanted.trim() {
            "" => Vec::new(),
            wanted => store.search_listings(wanted, MOST_FOUND)?,
        };
        let entries = &self.entries;
        let is_new = |share: &Listing| !entries.iter().any(|e| e.company.share == share.id);
        self.others.retain(is_new);
        self.row = 0;
        Ok(())
    }

    fn rows(&self) -> usize {
        self.shown.len() + self.others.len()
    }

    pub fn step(&mut self, key: KeyCode) {
        let mut table = TableState::default().with_selected(self.row);
        step_in(&mut table, key, self.rows());
        self.row = table.selected().unwrap_or(0);
    }

    /// Picks a row, counted as in `row`.
    pub fn pick_row(&mut self, row: usize) {
        self.row = row.min(self.rows().saturating_sub(1));
    }

    pub fn pick(&mut self, share: &ShareId) {
        let mut shown = self.shown.iter();
        let place = shown.position(|place| self.entries[*place].company.share == *share);
        self.row = place.unwrap_or(self.row);
    }

    pub fn picked(&self) -> Option<Picked<'_>> {
        match self.shown.get(self.row) {
            Some(_) => Some(Picked::Company),
            None => {
                let share = self.others.get(self.row - self.shown.len())?;
                Some(Picked::Share(share))
            }
        }
    }

    pub fn picked_company(&self) -> Option<&CompanySummary> {
        let place = self.shown.get(self.row)?;
        Some(&self.entries.get(*place)?.company)
    }

    /// All companies on the list.
    pub fn shares(&self) -> Vec<ShareId> {
        let shares = self.entries.iter().map(|entry| &entry.company.share);
        shares.cloned().collect()
    }

    /// What can be fetched now. Results in India need a key.
    pub fn behind(&self, store: &Store, has_key: bool, now: Timestamp) -> Result<Behind> {
        let mut behind = Behind::default();
        for entry in &self.entries {
            let share = &entry.company.share;
            let history = store.price_history(share)?;
            if history.is_none_or(|history| sync::is_behind(share.market(), &history, now)) {
                behind.prices.push(share.clone());
            }
            let listing = listing_of(store, &entry.company)?;
            if results::is_due(store, &listing, has_key, now)? {
                behind.results.push(share.clone());
            }
            if sync::is_comparison_due(store, share)? {
                behind.comparisons.push(share.clone());
            }
        }
        Ok(behind)
    }

    /// Works out the facts of some companies, first those on the screen. Tells
    /// whether there were any left to do.
    pub fn work_out(&mut self, store: &Store, now: Timestamp) -> Result<bool> {
        let start = Instant::now();
        let first = self.table.offset().min(self.shown.len());
        let visible = self.shown[first..].iter().chain(&self.shown).copied();
        let places: Vec<usize> = visible.chain(0..self.entries.len()).collect();
        let mut worked = false;
        for place in places {
            let entry = &mut self.entries[place];
            if !entry.is_old {
                continue;
            }
            if worked && start.elapsed() > TURN {
                break;
            }
            entry.facts = Some(facts(store, &entry.company, now)?);
            entry.is_old = false;
            worked = true;
        }
        Ok(worked)
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, spots: &mut Spots) {
        let is_searching = !self.query.trim().is_empty();
        let help_height = if area.height >= 24 { 5 } else { 0 };
        let mine = u16::try_from(self.shown.len()).unwrap_or(u16::MAX);
        let (list, below) = if is_searching {
            let most = (area.height - 3) / 2;
            let list = Constraint::Length(mine.saturating_add(3).clamp(4, most.max(4)));
            (list, Constraint::Fill(1))
        } else {
            (Constraint::Fill(1), Constraint::Length(help_height))
        };
        let [search, list, below] =
            Layout::vertical([Constraint::Length(3), list, below]).areas(area);
        self.draw_search(frame, search);
        spots.add(search, Spot::Search);
        if self.entries.is_empty() && !is_searching {
            draw_welcome(frame, list);
        } else {
            self.draw_list(frame, list, spots);
        }
        if is_searching {
            self.draw_others(frame, below, spots);
        } else if help_height > 0 {
            draw_help(frame, below);
        }
    }

    fn draw_search(&self, frame: &mut Frame, area: Rect) {
        let mut line = Line::from(Span::styled("/ ", theme::blue()));
        if self.typing {
            line.push_span(self.query.as_str());
            line.push_span(Span::styled("▏", theme::blue()));
        } else if !self.query.is_empty() {
            line.push_span(self.query.as_str());
        }
        if self.query.is_empty() {
            let text = if self.typing {
                "type a name, for example tata steel"
            } else {
                "click or press / to search all shares in India and the US"
            };
            line.push_span(Span::styled(text, theme::quiet()));
        }
        let mut block = panel(heading("Search by name, symbol or ISIN"));
        if self.typing {
            block = block.border_style(theme::blue());
        }
        frame.render_widget(Paragraph::new(line).block(block), area);
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect, spots: &mut Spots) {
        let mut title = heading("Watchlist");
        let count = self.shown.len();
        if count != self.entries.len() {
            let of_all = format!("  {count} of {}", self.entries.len());
            title.push_span(Span::styled(of_all, theme::quiet()));
        }
        let block = panel(title);
        let inner = block.inner(area);
        let width = inner.width;
        // What a narrow window has no room for is left out, column by column.
        let (has_names, has_dates, has_results) = (width >= 70, width >= 88, width >= 120);
        // Every second line stays empty when all rows fit that way.
        let is_roomy = 2 * count + 4 <= usize::from(area.height);
        let gap = u16::from(is_roomy);

        let mut columns = vec![(Cell::from("Symbol"), Constraint::Length(12))];
        if has_names {
            columns.push(("Company".into(), Constraint::Fill(1)));
        }
        columns.push(("Stars".into(), Constraint::Length(9)));
        columns.push((theme::right("Close"), Constraint::Length(11)));
        if has_dates {
            columns.push((theme::right("Price date"), Constraint::Length(11)));
        }
        if has_results {
            columns.push((theme::right("Results to"), Constraint::Length(10)));
        }
        let data = Constraint::Length(24);
        columns.push((" Data".into(), data));
        let (names, widths): (Vec<Cell>, Vec<Constraint>) = columns.into_iter().unzip();

        let rows = self.shown.iter().map(|place| {
            let Entry { company, facts, .. } = &self.entries[*place];
            let symbol = company.symbol.as_deref().unwrap_or(company.share.as_str());
            let mut cells = vec![Cell::from(Span::from(symbol).bold())];
            if has_names {
                cells.push(short(&company.name).into());
            }
            let none = || theme::right(Span::styled("–", theme::quiet()));
            let Some(facts) = facts else {
                return Row::new(cells).bottom_margin(gap);
            };
            cells.push(match facts.stars {
                Some(count) => Line::from(theme::stars(count)).into(),
                None => Span::styled("No rating", theme::quiet()).into(),
            });
            let (close, day) = match &facts.close {
                Some((close, day)) => (theme::right(close.as_str()), Some(day)),
                None => (none(), None),
            };
            cells.push(close);
            if has_dates {
                let day = day.map(|day| day.strftime("%d %b %Y").to_string());
                cells.push(day.map_or_else(none, theme::right));
            }
            if has_results {
                let to = facts.results_to;
                let to = to.map(|day| day.strftime("%b %Y").to_string());
                cells.push(to.map_or_else(none, theme::right));
            }
            let is_coming = facts.close.is_none() && self.coming.contains(company.share.as_str());
            let (tone, note) = match is_coming {
                true => (Tone::Middling, "Prices on their way"),
                false => (facts.tone, facts.note.as_str()),
            };
            let text = match tone {
                Tone::Good => theme::quiet(),
                tone => tone.style(),
            };
            cells.push(Cell::from(Line::from(vec![
                Span::styled(" ● ", tone.style()),
                Span::styled(note, text),
            ])));
            Row::new(cells).bottom_margin(gap)
        });
        let header = Row::new(names).style(theme::quiet()).bottom_margin(gap);
        let table = Table::new(rows, widths)
            .header(header)
            .column_spacing(if has_results { 2 } else { 1 })
            .row_highlight_style(theme::picked())
            .block(block);
        self.table.select((self.row < count).then_some(self.row));
        frame.render_stateful_widget(table, area, &mut self.table);
        let rows = below_header(inner, 1 + gap);
        spots.add_rows(rows, 1 + gap, self.table.offset(), count, 0);
    }

    fn draw_others(&mut self, frame: &mut Frame, area: Rect, spots: &mut Spots) {
        let block = panel(heading("Other shares: Enter adds one to the watchlist"));
        let rows_area = below_header(block.inner(area), 1);
        if self.others.is_empty() {
            let text = Line::styled("No other share matches", theme::quiet());
            frame.render_widget(Paragraph::new(text).block(block), area);
            return;
        }
        let rows = self.others.iter().map(|share| {
            Row::new(vec![
                Cell::from(Span::from(share.symbol.as_str()).bold()),
                share.name.as_str().into(),
                share.traded_on().into(),
                Span::styled(share.id.as_str(), theme::quiet()).into(),
            ])
        });
        let widths = [
            Constraint::Length(12),
            Constraint::Fill(1),
            Constraint::Length(13),
            Constraint::Length(13),
        ];
        let table = Table::new(rows, widths)
            .header(Row::new(["Symbol", "Company", "Traded on", "ID"]).style(theme::quiet()))
            .column_spacing(2)
            .row_highlight_style(theme::picked())
            .block(block);
        self.others_table
            .select(self.row.checked_sub(self.shown.len()));
        frame.render_stateful_widget(table, area, &mut self.others_table);
        let (offset, count) = (self.others_table.offset(), self.others.len());
        spots.add_rows(rows_area, 1, offset, count, self.shown.len());
    }
}

/// A name without the word that nearly all of them end with.
fn short(name: &str) -> &str {
    let ends = [" Limited", " LIMITED", " LTD", " Ltd", " Ltd.", " LTD."];
    let mut without = ends.iter().filter_map(|end| name.strip_suffix(end));
    without.next().unwrap_or(name)
}

fn draw_welcome(frame: &mut Frame, area: Rect) {
    let key = |key, what| Line::from(vec![Span::styled(key, theme::gold()), Span::from(what)]);
    let mut lines = Vec::new();
    if area.height >= 19 && area.width >= 75 {
        lines.push(Line::default());
        lines.extend(logo::lines().map(|(word, star)| {
            Line::from(vec![
                Span::from(word).bold(),
                Span::styled(star, theme::gold()),
            ])
        }));
        lines.push(Line::default());
    }
    lines.extend([
        Line::from("Your watchlist is empty.").bold(),
        Line::default(),
        key("a  ", "add a company: type its name, then press Enter"),
        key(
            "k  ",
            "free keys: faster prices, and results of companies in India",
        ),
        key("6  ", "import results that you downloaded from NSE or BSE"),
        key("q  ", "leave"),
        Line::default(),
        Line::styled(
            "The mouse works too. For the commands see stockstar --help",
            theme::quiet(),
        ),
    ]);
    let block = panel(heading("Watchlist"));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let text = "No rating is shown when core data is missing. It is never guessed.\n\
                A loss in the latest year caps a company at 2 stars.\n\
                Old data keeps its date and is marked stale.";
    let text = Paragraph::new(text).style(theme::quiet());
    let block = panel(heading("How to read this"));
    frame.render_widget(text.wrap(Wrap { trim: true }).block(block), area);
}

fn facts(store: &Store, company: &CompanySummary, now: Timestamp) -> Result<Facts> {
    let market = company.share.market();
    let history = store.price_history(&company.share)?;
    let is_behind = history.as_ref().is_some_and(|h| is_stale(market, h, now));
    let last = history.and_then(|history| history.last);
    let close = last.map(|bar| {
        let close = price(bar.close, market);
        (format!("{}{close}", sign(market.currency())), bar.day)
    });
    let assessment = rate(store, company, None, now)?.map(|(_, assessment)| assessment);
    let held = match market {
        Market::India => {
            let filings = store.filings(&company.share)?;
            filings.iter().map(|filing| filing.held.len()).sum()
        }
        Market::UnitedStates => 0,
    };
    let mut results_to = company.last_period_end;
    if assessment.as_ref().is_some_and(is_from_service) {
        let found = store.collected(&company.share)?;
        let figures = found.iter().flat_map(|found| &found.figures);
        results_to = figures.map(|stored| stored.figure.period.end()).max();
    }
    let (tone, note) = match (&assessment, &close) {
        (_, None) => (Tone::Neutral, "No prices yet".to_owned()),
        (None, _) if market == Market::UnitedStates => {
            (Tone::Neutral, "No results to rate".to_owned())
        }
        (None, _) => (Tone::Neutral, "Results missing".to_owned()),
        (Some(assessment), _) => condition(assessment, market, held, is_behind),
    };
    let stars = assessment.and_then(|assessment| match assessment.verdict {
        Verdict::Rated { stars, .. } => Some(stars),
        Verdict::NotRated { .. } => None,
    });
    Ok(Facts {
        stars,
        close,
        results_to,
        tone,
        note,
    })
}

/// The most important thing to know about the data behind a rating.
fn condition(
    assessment: &Assessment,
    market: Market,
    held: usize,
    is_behind: bool,
) -> (Tone, String) {
    let state = |kind| {
        let mut checks = assessment.checks.iter();
        checks.find(|check| check.kind == kind).map(|c| c.state)
    };
    let failed = |state: &CheckState| *state == CheckState::Failed;
    let mut kinds = assessment.checks.iter().map(|check| check.kind);
    if let Some(kind) = kinds.find(|kind| state(*kind).as_ref().is_some_and(failed)) {
        return (Tone::Bad, format!("Check failed: {}", kind.label()));
    }
    let capped = match &assessment.verdict {
        Verdict::Rated { capped, .. } => *capped,
        Verdict::NotRated { reasons } => {
            let is_missing = reasons
                .iter()
                .any(|reason| reason.ends_with("is not stored"));
            let text = if is_missing && market == Market::India {
                "Results missing"
            } else {
                "Enter shows why"
            };
            return (Tone::Neutral, text.to_owned());
        }
    };
    if state(CheckKind::Freshness) == Some(CheckState::Flagged) {
        // Prices that are a day behind are no reason for alarm.
        return match only_prices(assessment) && is_behind {
            true => (Tone::Middling, "New prices: press r".to_owned()),
            false => (Tone::Bad, "STALE: new data due".to_owned()),
        };
    }
    if capped {
        return (Tone::Middling, "Loss: capped at 2 stars".to_owned());
    }
    if is_from_service(assessment) {
        return (Tone::Middling, "Not official results".to_owned());
    }
    match held {
        0 => {}
        1 => return (Tone::Middling, "1 figure held back".to_owned()),
        count => return (Tone::Middling, format!("{count} figures held back")),
    }
    if let Some(measures) = measures(assessment) {
        return (Tone::Middling, measures);
    }
    let flagged = |check: &&_| {
        let check: &stockstar_core::rating::Check = check;
        check.state == CheckState::Flagged
    };
    match assessment.checks.iter().find(flagged) {
        Some(check) => (Tone::Middling, format!("Note: {}", check.kind.label())),
        None => (Tone::Good, "All checks passed".to_owned()),
    }
}

/// Whether the results are all there and only prices are to be fetched.
fn only_prices(assessment: &Assessment) -> bool {
    let mut checks = assessment.checks.iter();
    let freshness = checks.find(|check| check.kind == CheckKind::Freshness);
    freshness.is_some_and(|check| !check.detail.contains("results"))
}
