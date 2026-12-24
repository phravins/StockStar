//! The fields for the keys to services that need one. They open over any
//! screen.

use ratatui::{
    Frame,
    crossterm::event::KeyCode,
    layout::Rect,
    style::Stylize,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};
use stockstar_sources::key::{Key, Service};

use super::{
    mouse::{Spot, Spots},
    theme::{self, Tone, heading, panel},
};

/// Many times longer than a key. More than that was pasted by mistake.
const LONGEST: usize = 8 * 1024;

/// How many lines there are for one service, and before the first one.
const LINES: u16 = 4;
const FIRST: u16 = 2;

#[derive(Default)]
pub struct Connect {
    /// What was typed or pasted for each service. The screen shows only how
    /// much it is.
    typed: [String; Service::ALL.len()],
    /// The field that the keys go into.
    row: usize,
    trouble: Option<&'static str>,
}

/// Which key is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Known {
    #[default]
    None,
    Saved,
    /// It is in an environment variable, which counts more than the file.
    Set,
}

impl Known {
    pub fn of(service: Service) -> Self {
        match (Key::of_environment(service), Key::of_user(service)) {
            (Some(_), _) => Self::Set,
            (None, Some(_)) => Self::Saved,
            (None, None) => Self::None,
        }
    }
}

/// The keys that are there, in the order of [`Service::ALL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KnownKeys([Known; Service::ALL.len()]);

impl KnownKeys {
    pub fn of_user() -> Self {
        Self(Service::ALL.map(Known::of))
    }

    pub fn get(self, service: Service) -> Known {
        self.0[place(service)]
    }

    pub fn set(&mut self, service: Service, known: Known) {
        self.0[place(service)] = known;
    }

    pub fn has(self, service: Service) -> bool {
        self.get(service) != Known::None
    }
}

fn place(service: Service) -> usize {
    let mut all = Service::ALL.iter();
    all.position(|other| *other == service).unwrap_or(0)
}

/// What the user wants.
#[derive(Debug, PartialEq, Eq)]
pub enum Wish {
    Nothing,
    Close,
    OpenPage(Service),
    Try(Service, Key),
    Forget(Service),
}

const fn what(service: Service, on_hold: bool) -> &'static str {
    match service {
        Service::TwelveData => "prices in the US within seconds",
        Service::Fincrux if on_hold => "results in India, off until compared",
        Service::Fincrux => "results of companies on NSE, not official",
    }
}

impl Connect {
    fn service(&self) -> Service {
        Service::ALL[self.row]
    }

    /// The keys go into this field now.
    pub fn pick(&mut self, row: usize) {
        self.trouble = None;
        self.row = row.min(Service::ALL.len() - 1);
    }

    pub fn act_on(&mut self, key: KeyCode) -> Wish {
        self.trouble = None;
        let service = self.service();
        let typed = &mut self.typed[self.row];
        match key {
            KeyCode::Char(letter) if typed.len() < LONGEST => typed.push(letter),
            KeyCode::Backspace => {
                typed.pop();
            }
            KeyCode::Up => self.pick(self.row.saturating_sub(1)),
            KeyCode::Down => self.pick(self.row + 1),
            KeyCode::Esc => return Wish::Close,
            KeyCode::Tab => return Wish::OpenPage(service),
            KeyCode::Delete => return Wish::Forget(service),
            KeyCode::Enter => match Key::new(typed) {
                Some(key) => return Wish::Try(service, key),
                None if typed.trim().is_empty() => {
                    self.trouble = Some("There is nothing in the field yet");
                }
                None => {
                    typed.clear();
                    self.trouble = Some("That is no key: it has spaces or other odd letters");
                }
            },
            _ => {}
        }
        Wish::Nothing
    }

    /// `on_hold` tells that results from Fincrux are not used yet.
    pub fn draw(
        &self,
        frame: &mut Frame,
        area: Rect,
        known: KnownKeys,
        on_hold: bool,
        spots: &mut Spots,
    ) {
        let block = panel(heading("Keys")).border_style(theme::blue());
        let inner = block.inner(area);
        let quiet = |text: &'static str| Line::styled(text, theme::quiet());
        let mut lines = vec![
            Line::from("With a free key the data comes by itself, and faster.").bold(),
            Line::default(),
        ];
        for (row, service) in Service::ALL.into_iter().enumerate() {
            let what = what(service, on_hold);
            lines.extend(self.field(row, what, known.get(service), inner.width));
            lines.push(Line::default());
            let top = inner.y + FIRST + LINES * u16::try_from(row).unwrap_or(0);
            let part = Rect {
                y: top,
                height: LINES - 1,
                ..inner
            };
            spots.add(part.intersection(inner), Spot::Field(row));
            let page = Rect {
                y: top + LINES - 2,
                height: 1,
                ..inner
            };
            spots.add(page.intersection(inner), Spot::Page(row));
        }
        lines.push(match self.trouble {
            Some(trouble) => Line::styled(trouble, Tone::Bad.style()),
            None => quiet("Copy the key there, paste it with Ctrl+V, press Enter."),
        });
        lines.push(quiet("Each is kept in a file of your user here, and sent"));
        lines.push(quiet("to its own service only."));
        frame.render_widget(Clear, area);
        let text = Paragraph::new(lines).block(block.style(theme::page()));
        frame.render_widget(text, area);
    }

    /// The three lines of one service.
    fn field(
        &self,
        row: usize,
        what: &'static str,
        known: Known,
        width: u16,
    ) -> [Line<'static>; 3] {
        let service = Service::ALL[row];
        let is_picked = row == self.row;
        let name = Span::from(format!("{:<13}", service.name()));
        let name = if is_picked {
            name.bold().style(theme::blue())
        } else {
            name.bold()
        };
        let title = Line::from(vec![name, Span::styled(what, theme::quiet())]);
        let count = self.typed[row].chars().count();
        let room = usize::from(width.saturating_sub(20));
        let mut field = Line::from(Span::styled(
            if is_picked { "› " } else { "  " },
            theme::blue(),
        ));
        field.push_span("•".repeat(count.min(room)));
        if is_picked {
            field.push_span(Span::styled("▏", theme::blue()));
        }
        field.push_span(match (count, known) {
            (0, Known::None) => Span::styled("no key yet", theme::quiet()),
            (0, Known::Saved) => {
                Span::styled("a key is saved; a new one replaces it", Tone::Good.style())
            }
            (0, Known::Set) => Span::styled(
                format!("set by {}", service.variable()),
                Tone::Middling.style(),
            ),
            (count, _) => Span::styled(format!(" {count} letters"), theme::quiet()),
        });
        let page = service.page().trim_start_matches("https://");
        let page = Line::from(vec![
            Span::styled("  Get it free at ", theme::quiet()),
            Span::from(page).underlined(),
        ]);
        [title, field, page]
    }
}
