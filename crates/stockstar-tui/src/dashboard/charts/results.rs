//! Revenue and profit by year, as bars below the chart of the price.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};
use rust_decimal::{Decimal, prelude::ToPrimitive};

use super::{
    super::{
        company::Year,
        overview::{unit, year_name},
        theme::{self, Tone, heading, panel},
    },
    Company,
};

pub fn draw(frame: &mut Frame, area: Rect, company: &Company) {
    let [left, right] = Layout::horizontal([Constraint::Fill(1); 2]).areas(area);
    let Some(latest) = company.years.last() else {
        return;
    };
    let (_, unit) = unit(latest.currency);
    let sales = match company.figures.iter().any(is_interest) {
        true => "Interest earned",
        false => "Revenue",
    };
    draw_bars(
        frame,
        left,
        company,
        &format!("{sales}, {unit}"),
        |year| year.sales,
        |_| theme::blue(),
    );
    let title = format!("Net profit or loss, {unit}");
    draw_bars(
        frame,
        right,
        company,
        &title,
        |year| year.profit,
        |value| {
            let tone = if value.is_sign_negative() {
                Tone::Bad
            } else {
                Tone::Good
            };
            tone.style()
        },
    );
}

fn is_interest(stored: &stockstar_core::StoredFigure) -> bool {
    stored.figure.metric == stockstar_core::Metric::InterestEarned
}

/// One bar for each year, all from the same start, with the amount beside it.
fn draw_bars(
    frame: &mut Frame,
    area: Rect,
    company: &Company,
    title: &str,
    take: fn(&Year) -> Option<Decimal>,
    style: fn(Decimal) -> Style,
) {
    let block = panel(heading(title));
    let inner = block.inner(area);
    let digits = company.market().digits();
    let values = company.years.iter().filter_map(take);
    let largest = values.map(|value| value.abs()).max().unwrap_or_default();
    let names: Vec<String> = company.years.iter().map(year_name).collect();
    let name_width = names.iter().map(String::len).max().unwrap_or(0);
    let amounts: Vec<Option<(Decimal, String)>> = company
        .years
        .iter()
        .map(|year| {
            let value = take(year)?;
            let amount = digits.group(value / unit(year.currency).0, 0);
            let loss = if value.is_sign_negative() {
                " loss"
            } else {
                ""
            };
            Some((value, amount + loss))
        })
        .collect();
    let amount_width = amounts.iter().flatten().map(|(_, text)| text.len()).max();
    let room = usize::from(inner.width)
        .saturating_sub(name_width + amount_width.unwrap_or(0) + 4)
        .max(1);
    let lines = names.into_iter().zip(amounts).map(|(name, amount)| {
        let name = Span::styled(format!("{name:<name_width$}  "), theme::quiet());
        let Some((value, text)) = amount else {
            return Line::from(vec![name, Span::styled("not stored", theme::quiet())]);
        };
        let part = value
            .abs()
            .checked_div(largest)
            .and_then(|part| part.to_f64());
        let bar = eighths(part.unwrap_or(0.0) * room as f64);
        let is_loss = value.is_sign_negative();
        let amount = Span::styled(
            format!("  {text}"),
            if is_loss { style(value) } else { theme::page() },
        );
        Line::from(vec![name, Span::styled(bar, style(value)), amount])
    });
    frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()).block(block), area);
}

/// A bar that is exact to an eighth of a letter.
fn eighths(length: f64) -> String {
    let parts = (length * 8.0).round().max(1.0) as usize;
    let mut bar = "█".repeat(parts / 8);
    let rest = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    bar.push_str(rest[parts % 8]);
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_are_exact_to_an_eighth() {
        assert_eq!(eighths(2.0), "██");
        assert_eq!(eighths(1.5), "█▌");
        // Something is always there to see.
        assert_eq!(eighths(0.0), "▏");
    }
}
