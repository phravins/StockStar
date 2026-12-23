//! The logo at the top of the help and on the empty dashboard: the word Stock
//! and a star.
//!
//! The text has colour codes. The help leaves them out when it does not go to a
//! terminal, or when `NO_COLOR` is set.

pub const LOGO: &str = concat!(
    // The help drops empty lines at its start, but not one with a colour code.
    "\u{1b}[0m\n",
    "  \u{1b}[1m                                               \u{1b}[0m    \u{1b}[38;5;220m       ▄█▄\u{1b}[0m\n",
    "  \u{1b}[1m ▄█████▄     ██                         ██     \u{1b}[0m    \u{1b}[38;5;220m      █████\u{1b}[0m\n",
    "  \u{1b}[1m██▀   ▀██    ██                         ██     \u{1b}[0m    \u{1b}[38;5;220m▄▄▄▄▄███████▄▄▄▄▄\u{1b}[0m\n",
    "  \u{1b}[1m▀██▄▄▄▄    ██████   ▄█████▄    ▄█████▄  ██  ▄██\u{1b}[0m    \u{1b}[38;5;220m ▀█████████████▀\u{1b}[0m\n",
    "  \u{1b}[1m  ▀▀▀▀██▄    ██    ██▀   ▀██  ██▀   ▀▀  ██▄██▀ \u{1b}[0m    \u{1b}[38;5;220m   ▀█████████▀\u{1b}[0m\n",
    "  \u{1b}[1m██▄   ▄██    ██    ██▄   ▄██  ██▄   ▄▄  ██▀██▄ \u{1b}[0m    \u{1b}[38;5;220m   ▄█████████▄\u{1b}[0m\n",
    "  \u{1b}[1m ▀█████▀     ▀███   ▀█████▀    ▀█████▀  ██  ▀██\u{1b}[0m    \u{1b}[38;5;220m  ▄██▀▀   ▀▀██▄\u{1b}[0m",
);

/// The logo without colour codes, line by line: the word, and the star with
/// the gap before it.
pub fn lines() -> impl Iterator<Item = (&'static str, String)> {
    LOGO.lines().skip(1).filter_map(|line| {
        let parts = line.split('\u{1b}').filter_map(|part| part.split_once('m'));
        let mut texts = parts.map(|(_, text)| text);
        let word = texts.next()?;
        Some((word, texts.collect()))
    })
}

pub const ABOUT: &str = concat!(
    "\u{1b}[1mStock⭐\u{1b}[0m ",
    env!("CARGO_PKG_VERSION"),
    "  Prices, results and ratings of listed companies, in your terminal",
);

pub const FIRST_STEPS: &str = "\
\u{1b}[1;4mFirst steps:\u{1b}[0m
  stockstar                     Open the dashboard; everything works there by mouse or keys
  stockstar search tata steel   Find the symbol of a company
  stockstar fetch TATASTEEL     Get its prices
  stockstar export TATASTEEL    Write a PDF, an Excel file and CSV files

Guides: https://github.com/phravins/StockStar/tree/main/docs";
