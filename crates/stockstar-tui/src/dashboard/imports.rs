//! The sixth screen: results files on this computer, and what became of them.

use std::path::{Path, PathBuf};

use ratatui::{
    Frame,
    crossterm::event::KeyCode,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState, Wrap},
};
use stockstar_core::clean_text;

use super::{
    mouse::{Spot, Spots, below_header},
    step_in,
    theme::{self, Tone, heading, panel},
    worker::FileState,
};
use crate::commands::import::{downloads, xml_files};

#[derive(Default)]
pub struct Imports {
    folder: Option<PathBuf>,
    files: Vec<File>,
    table: TableState,
    /// Another folder or file, while the user types it.
    pub typing: Option<String>,
    /// Why the folder cannot be read.
    trouble: Option<String>,
}

struct File {
    path: PathBuf,
    state: FileState,
    account: Vec<String>,
}

impl File {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: FileState::Listed,
            account: Vec::new(),
        }
    }
}

impl Imports {
    /// Lists the files of the folder. Without `again` a list that is already
    /// there stays.
    pub fn read_folder(&mut self, again: bool) {
        if self.folder.is_some() && !again {
            return;
        }
        let folder = match self.folder.take() {
            Some(folder) => Ok(folder),
            None => downloads(),
        };
        let files = folder.and_then(|folder| {
            let files = xml_files(&folder);
            self.folder = Some(folder);
            files
        });
        self.trouble = files.as_ref().err().map(|error| format!("{error:#}"));
        let before = std::mem::take(&mut self.files);
        let mut before: Vec<File> = before.into_iter().collect();
        for path in files.unwrap_or_default() {
            let known = before.iter().position(|file| file.path == path);
            let known = known.map(|place| before.swap_remove(place));
            self.files.push(known.unwrap_or_else(|| File::new(path)));
        }
        let picked = (!self.files.is_empty()).then_some(0);
        self.table = TableState::default().with_selected(picked);
    }

    /// Takes a key while a path is typed. Tells whether one is.
    pub fn type_path(&mut self, key: KeyCode) -> bool {
        let Some(text) = &mut self.typing else {
            return false;
        };
        match key {
            KeyCode::Char(letter) => text.push(letter),
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Esc => self.typing = None,
            KeyCode::Enter => {
                let path = full_path(text);
                self.typing = None;
                self.use_path(path);
            }
            _ => {}
        }
        true
    }

    fn use_path(&mut self, path: PathBuf) {
        if path.is_file() {
            self.files.retain(|file| file.path != path);
            self.files.insert(0, File::new(path));
            self.table.select(Some(0));
            self.trouble = None;
        } else {
            self.folder = Some(path);
            self.files.clear();
            self.read_folder(true);
        }
    }

    pub fn pick_row(&mut self, row: usize) {
        self.table.select((row < self.files.len()).then_some(row));
    }

    /// Acts on a key, and gives the files that are to be imported.
    pub fn act_on(&mut self, key: KeyCode) -> Option<Vec<PathBuf>> {
        let wanted: Vec<usize> = match key {
            KeyCode::Enter => self.table.selected().into_iter().collect(),
            KeyCode::Char('i') => (0..self.files.len()).collect(),
            KeyCode::Char('f') => {
                self.typing = Some(String::new());
                return None;
            }
            KeyCode::Char('r') => {
                self.read_folder(true);
                return None;
            }
            _ => {
                step_in(&mut self.table, key, self.files.len());
                return None;
            }
        };
        let mut files = Vec::new();
        for place in wanted {
            if let Some(file) = self.files.get_mut(place) {
                file.state = FileState::Waiting;
                file.account.clear();
                files.push(file.path.clone());
            }
        }
        (!files.is_empty()).then_some(files)
    }

    pub fn hear(&mut self, path: &Path, state: FileState, account: Vec<String>) {
        if let Some(file) = self.files.iter_mut().find(|file| file.path == path) {
            file.state = state;
            file.account = account;
        }
    }

    /// What became of all files, in one line.
    pub fn summary(&self) -> (Tone, String) {
        let count = |state| self.files.iter().filter(|file| file.state == state).count();
        let failed = count(FileState::Failed);
        let parts = [
            (count(FileState::Stored), "imported"),
            (count(FileState::AlreadyStored), "already stored"),
            (count(FileState::NoResults), "without results"),
            (failed, "failed"),
        ];
        let parts = parts.iter().filter(|(count, _)| *count > 0);
        let parts: Vec<String> = parts
            .map(|(count, what)| format!("{count} {what}"))
            .collect();
        let text = format!("Files: {}", parts.join(", "));
        let tone = if failed > 0 {
            Tone::Middling
        } else {
            Tone::Good
        };
        (tone, text)
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, spots: &mut Spots) {
        let [folder, list, detail] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Fill(1),
            Constraint::Length(9),
        ])
        .areas(area);
        self.draw_folder(frame, folder);
        spots.add(folder, Spot::Folder);
        self.draw_list(frame, list, spots);
        self.draw_detail(frame, detail);
    }

    fn draw_folder(&self, frame: &mut Frame, area: Rect) {
        let (title, line) = match &self.typing {
            Some(text) => (
                "Type a folder or a file, for example ~/Documents/results",
                Line::from(vec![text.as_str().into(), Span::styled("▏", theme::blue())]),
            ),
            None => {
                let folder = self.folder.as_deref().unwrap_or(Path::new(""));
                let folder = clean_text(&folder.display().to_string());
                ("Results files (XBRL) in this folder", Line::from(folder))
            }
        };
        let mut block = panel(heading(title));
        if self.typing.is_some() {
            block = block.border_style(theme::blue());
        }
        frame.render_widget(Paragraph::new(line).block(block), area);
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect, spots: &mut Spots) {
        let block = panel(heading(match self.files.len() {
            0 => "Files".to_owned(),
            1 => "1 file".to_owned(),
            count => format!("{count} files"),
        }));
        let rows_area = below_header(block.inner(area), 1);
        if self.files.is_empty() {
            let mut lines = Vec::new();
            if let Some(trouble) = &self.trouble {
                lines.push(Line::styled(trouble.as_str(), Tone::Bad.style()));
            }
            lines.push(Line::from("There are no XML files here."));
            lines.push(Line::default());
            lines.push(Line::styled(
                "Pick a company on the watchlist, press 4 and then o: that opens the page of the \
                 exchange. Download the XBRL files (.xml, not iXBRL) of its results, come back \
                 and press r.",
                theme::quiet(),
            ));
            let text = Paragraph::new(lines).wrap(Wrap { trim: true });
            frame.render_widget(text.block(block), area);
            return;
        }
        let rows = self.files.iter().map(|file| {
            let (tone, word) = match file.state {
                FileState::Listed => (Tone::Neutral, "not read yet"),
                FileState::Waiting => (Tone::Middling, "waiting"),
                FileState::Stored => (Tone::Good, "imported"),
                FileState::AlreadyStored => (Tone::Good, "already stored"),
                FileState::NoResults => (Tone::Neutral, "without results"),
                FileState::Failed => (Tone::Bad, "FAILED"),
            };
            let result = Span::styled(format!("● {word}"), tone.style());
            Row::new([Cell::from(name(&file.path)), Cell::from(result)])
        });
        let list = Table::new(rows, [Constraint::Fill(1), Constraint::Length(20)])
            .header(Row::new(["File", "Result"]).style(theme::quiet()))
            .row_highlight_style(theme::picked())
            .block(block);
        frame.render_stateful_widget(list, area, &mut self.table);
        spots.add_rows(rows_area, 1, self.table.offset(), self.files.len(), 0);
    }

    fn draw_detail(&self, frame: &mut Frame, area: Rect) {
        let picked = self.table.selected().and_then(|row| self.files.get(row));
        let lines: Vec<Line> = match picked {
            Some(file) if !file.account.is_empty() => file
                .account
                .iter()
                .map(|line| line.as_str().into())
                .collect(),
            Some(_) => vec![
                Line::from("Enter imports this file, and i all of them.").bold(),
                Line::styled(
                    "Other files in the folder do no harm: they are told apart, and nothing is \
                     stored twice.",
                    theme::quiet(),
                ),
            ],
            None => Vec::new(),
        };
        let title = picked.map_or_else(|| "The picked file".to_owned(), |file| name(&file.path));
        let text = Paragraph::new(lines).wrap(Wrap { trim: true });
        frame.render_widget(text.block(panel(heading(title))), area);
    }
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    clean_text(&name.to_string_lossy())
}

/// A typed path, where `~` is the home folder. Terminals put quotes around a
/// file that is dropped on them.
fn full_path(typed: &str) -> PathBuf {
    let typed = typed.trim().trim_matches(['"', '\'']);
    let home = directories::UserDirs::new().map(|dirs| dirs.home_dir().to_owned());
    match (typed.strip_prefix('~'), home) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(typed),
    }
}
