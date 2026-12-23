//! The field for the token of Upstox, which opens over any screen.

use ratatui::{
    Frame,
    crossterm::event::KeyCode,
    layout::Rect,
    style::Stylize,
    text::{Line, Span},
    widgets::{Clear, Paragraph, Wrap},
};
use stockstar_sources::upstox::Token;

use super::theme::{self, Tone, heading, panel};

/// Where the user makes a token.
pub const PAGE: &str = "https://account.upstox.com/developer/apps";

/// Many times longer than a token. More than that was pasted by mistake.
const LONGEST: usize = 8 * 1024;

#[derive(Default)]
pub struct Connect {
    /// What was typed or pasted. The screen shows only how much it is.
    typed: String,
    trouble: Option<&'static str>,
}

/// Which token is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    None,
    Saved,
    /// It is in an environment variable, which counts more than the file.
    Set,
}

/// What the user wants.
#[derive(Debug, PartialEq, Eq)]
pub enum Wish {
    Nothing,
    Close,
    OpenPage,
    Try(Token),
    Forget,
}

impl Connect {
    pub fn act_on(&mut self, key: KeyCode) -> Wish {
        self.trouble = None;
        match key {
            KeyCode::Char(letter) if self.typed.len() < LONGEST => self.typed.push(letter),
            KeyCode::Backspace => {
                self.typed.pop();
            }
            KeyCode::Esc => return Wish::Close,
            KeyCode::Tab => return Wish::OpenPage,
            KeyCode::Delete => return Wish::Forget,
            KeyCode::Enter => match Token::new(&self.typed) {
                Some(token) => return Wish::Try(token),
                None if self.typed.trim().is_empty() => {
                    self.trouble = Some("There is nothing in the field yet");
                }
                None => {
                    self.typed.clear();
                    self.trouble = Some("That is no token: it has spaces or other odd letters");
                }
            },
            _ => {}
        }
        Wish::Nothing
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, known: Known) {
        let step = |number, text| Line::from(vec![Span::styled(number, theme::gold()), text]);
        let quiet = |text| Line::styled(text, theme::quiet());
        let count = self.typed.chars().count();
        let room = usize::from(area.width.saturating_sub(30));
        let mut field = Line::from(Span::styled("› ", theme::blue()));
        field.push_span("•".repeat(count.min(room)));
        field.push_span(Span::styled("▏", theme::blue()));
        if count > 0 {
            field.push_span(Span::styled(format!(" {count} letters"), theme::quiet()));
        }
        let state = match (self.trouble, known) {
            (Some(trouble), _) => Line::styled(trouble, Tone::Bad.style()),
            (None, Known::None) => quiet("No token is saved yet."),
            (None, Known::Saved) => Line::styled(
                "A token is saved. A new one replaces it.",
                Tone::Good.style(),
            ),
            (None, Known::Set) => Line::styled(
                "STOCKSTAR_UPSTOX_TOKEN is set and counts more than a saved token.",
                Tone::Middling.style(),
            ),
        };
        let lines = vec![
            Line::from("Upstox has results of companies in India, for a free token.").bold(),
            quiet("StockStar does not use them yet: their numbers are checked first."),
            step("1  ", "Tab opens the page of Upstox; log in there".into()),
            step(
                "2  ",
                "Open Analytics, choose Generate Token and copy it".into(),
            ),
            step("3  ", "Paste it here with Ctrl+V and press Enter".into()),
            Line::default(),
            field,
            Line::default(),
            state,
            quiet("Kept in a file of your user here, and sent to Upstox only."),
        ];
        let block = panel(heading("Connect Upstox")).border_style(theme::blue());
        frame.render_widget(Clear, area);
        let text = Paragraph::new(lines).wrap(Wrap { trim: true });
        frame.render_widget(text.block(block.style(theme::page())), area);
    }
}
