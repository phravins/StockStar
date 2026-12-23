//! The second screen: the rating of one company in a few words, and what it is
//! made of.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, Wrap},
};
use rust_decimal::Decimal;
use stockstar_core::{
    Currency, Market,
    rating::{Assessment, Verdict},
};

use super::{
    company::{Company, Year},
    theme::{self, Tone, heading, panel, right},
    words::{behind, points_of, signed, strengths, suggestion, weak_points},
};
use crate::{
    commands::rate::measures,
    format::{price, sign},
};

pub fn draw(frame: &mut Frame, area: Rect, company: &Company) {
    let [top, rest] = Layout::vertical([Constraint::Length(7), Constraint::Fill(1)]).areas(area);
    let [left, right] = Layout::horizontal([Constraint::Fill(1); 2]).areas(top);
    draw_company(frame, left, company);
    draw_suggestion(frame, right, company);
    match &company.assessment {
        Some(assessment) if matches!(assessment.verdict, Verdict::Rated { .. }) => {
            draw_rating(frame, rest, assessment);
        }
        assessment => draw_unrated(frame, rest, company, assessment.as_ref()),
    }
}

fn draw_company(frame: &mut Frame, area: Rect, company: &Company) {
    let share = &company.listing;
    let mut lines = vec![Line::from(company.name().to_owned()).bold()];
    let place = match company.market() {
        Market::India => format!("{} · {} · {}", share.symbol, share.id, share.traded_on()),
        Market::UnitedStates => format!("{} · {}", share.symbol, share.traded_on()),
    };
    let room = area.width.saturating_sub(4);
    lines.push(theme::fit(Line::styled(place, theme::quiet()), room));
    let books = company.figures.first().map(|stored| {
        let basis = company
            .basis
            .map_or(String::new(), |basis| format!("{basis} · "));
        format!("{basis}{} · {}", stored.standard, stored.figure.currency)
    });
    let books = books.unwrap_or_else(|| "No results are stored".to_owned());
    lines.push(Line::styled(books, theme::quiet()));
    lines.push(price_line(company));
    let mut stars = Line::default();
    match company.assessment.as_ref().map(|found| &found.verdict) {
        Some(Verdict::Rated {
            stars: count,
            points,
            ..
        }) => {
            stars.spans = theme::stars(*count);
            stars.push_span(
                Span::from(format!("  {} of 5", super::words::one_place(*points))).bold(),
            );
        }
        _ => stars.push_span(Span::styled("No rating", theme::quiet())),
    }
    lines.push(stars);
    let block = panel(heading("Company"));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn price_line(company: &Company) -> Line<'static> {
    let Some(last) = company.bars.last() else {
        return Line::styled(
            "No prices are stored; press r to fetch them",
            theme::quiet(),
        );
    };
    let market = company.market();
    let close = format!("{}{}", sign(market.currency()), price(last.close, market));
    let mut line = Line::from(Span::from(close).bold());
    line.push_span(Span::styled(
        last.day.strftime(" on %d %b %Y").to_string(),
        theme::quiet(),
    ));
    if let Some(change) = company.day_change() {
        let tone = if change.is_sign_negative() {
            Tone::Bad
        } else {
            Tone::Good
        };
        line.push_span(Span::styled(format!("  {}", signed(change)), tone.style()));
    }
    if company.is_stale {
        line.push_span(Span::styled("  r fetches later days", theme::gold()));
    }
    line
}

fn draw_suggestion(frame: &mut Frame, area: Rect, company: &Company) {
    let mut lines = match &company.assessment {
        Some(assessment) => {
            let found = suggestion(assessment);
            vec![
                Line::styled(found.title, found.tone.style()).bold(),
                Line::from(found.text),
            ]
        }
        None => {
            let why = match company.market() {
                Market::UnitedStates => "The open data of the SEC has no results of this company.",
                Market::India => "A rating needs the results of three years and the prices.",
            };
            vec![Line::styled("No rating", theme::quiet()).bold(), why.into()]
        }
    };
    if let Some(newer) = &company.summary.newer {
        lines.push(Line::styled(newer.to_string(), theme::gold()));
    }
    lines.push(Line::styled(
        "From fixed rules. Not investment advice.",
        theme::quiet(),
    ));
    let block = panel(heading("Suggestion"));
    let text = Paragraph::new(lines).wrap(Wrap { trim: true });
    frame.render_widget(text.block(block), area);
}

fn draw_rating(frame: &mut Frame, area: Rect, assessment: &Assessment) {
    let count = u16::try_from(assessment.factors.len()).unwrap_or(0);
    let left_out = u16::try_from(assessment.left_out.len()).unwrap_or(0);
    let is_roomy = area.height >= 2 * count + 3 + 6 + left_out;
    let height = left_out + if is_roomy { 2 * count + 3 } else { count + 2 };
    let [factors, remarks] =
        Layout::vertical([Constraint::Length(height), Constraint::Fill(1)]).areas(area);

    let mut title = heading("What the stars are made of");
    if let Some(measures) = measures(assessment) {
        title.push_span(Span::styled(format!("  {measures}"), theme::quiet()));
    }
    let block = panel(title);
    let inner = block.inner(factors);
    let bar = if inner.width >= 100 { 24 } else { 12 };
    let mut lines = Vec::new();
    for factor in &assessment.factors {
        if is_roomy {
            lines.push(Line::default());
        }
        let points = points_of(assessment, factor.factor);
        let style = points.map_or(theme::quiet(), |p| Tone::of_points(p).style());
        let filled = points.map_or(0, |points| (points / 5.0 * bar as f64).round() as usize);
        let number = points.map_or("  –".to_owned(), |points| format!("{points:.1}"));
        let line = Line::from(vec![
            Span::from(format!("{:<17}", factor.factor.label())).bold(),
            Span::styled(format!("{:>3}%   ", factor.factor.weight()), theme::quiet()),
            Span::styled("█".repeat(filled), style),
            Span::styled("░".repeat(bar - filled), theme::lines()),
            Span::styled(format!("  {number}  "), style).bold(),
            Span::styled(behind(factor), theme::quiet()),
        ]);
        lines.push(theme::fit(line, inner.width));
    }
    for left in &assessment.left_out {
        let label = left.measure.label();
        let line = Line::from(vec![
            Span::from(format!("Left out: {label}. ")),
            Span::styled(left.because.as_str(), theme::quiet()),
        ]);
        lines.push(theme::fit(line, inner.width));
    }
    frame.render_widget(Paragraph::new(lines).block(block), factors);

    if remarks.height < 3 {
        return;
    }
    let [good, bad] = Layout::horizontal([Constraint::Fill(1); 2]).areas(remarks);
    for (area, title, tone, mark, remarks) in [
        (good, "Strengths", Tone::Good, "+ ", strengths(assessment)),
        (bad, "Weak points", Tone::Bad, "- ", weak_points(assessment)),
    ] {
        let mut lines: Vec<Line> = remarks
            .into_iter()
            .map(|remark| Line::from(vec![Span::styled(mark, tone.style()), remark.into()]))
            .collect();
        if lines.is_empty() {
            lines.push(Line::styled("None by these rules", theme::quiet()));
        }
        let text = Paragraph::new(lines).wrap(Wrap { trim: true });
        frame.render_widget(text.block(panel(heading(title))), area);
    }
}

/// Without a rating there is still something to show: why there is none, and
/// the results that are stored.
fn draw_unrated(frame: &mut Frame, area: Rect, company: &Company, assessment: Option<&Assessment>) {
    let mut lines = Vec::new();
    if let Some(Assessment {
        verdict: Verdict::NotRated { reasons },
        ..
    }) = assessment
    {
        for reason in reasons {
            let mark = Span::styled("- ", Tone::Bad.style());
            lines.push(Line::from(vec![mark, reason.as_str().into()]));
        }
    }
    let missing = company
        .quarters
        .iter()
        .filter(|(_, stored)| stored.is_none());
    let missing: Vec<String> = missing
        .map(|(end, _)| end.strftime("%B %Y").to_string())
        .collect();
    if !missing.is_empty() {
        lines.push(Line::from(vec![
            Span::from("Missing results: ").bold(),
            missing.join(", ").into(),
        ]));
        lines.push(Line::styled(
            "o opens the page with the files; after the download press 6 and i to import them",
            theme::gold(),
        ));
    }
    if lines.is_empty() && !company.years.is_empty() {
        draw_years(frame, area, company);
        return;
    }
    if lines.is_empty() {
        lines.push(Line::styled("No results are stored", theme::quiet()));
    }
    let height = u16::try_from(lines.len() + 4).unwrap_or(u16::MAX);
    let years = if company.years.is_empty() { 0 } else { 7 };
    let most = area.height.saturating_sub(years).max(5);
    let [reasons, years] =
        Layout::vertical([Constraint::Length(height.min(most)), Constraint::Fill(1)]).areas(area);
    let block = panel(heading("Why there is no rating"));
    let text = Paragraph::new(lines).wrap(Wrap { trim: true });
    frame.render_widget(text.block(block), reasons);
    if !company.years.is_empty() {
        draw_years(frame, years, company);
    }
}

/// The unit for large amounts: crore for rupees, and millions for the rest.
pub fn unit(currency: Currency) -> (Decimal, String) {
    let (size, word) = if currency == Currency::INR {
        (10_000_000, "crore")
    } else {
        (1_000_000, "million")
    };
    (Decimal::from(size), format!("{}{word}", spaced(currency)))
}

fn spaced(currency: Currency) -> String {
    format!("{} ", sign(currency).trim_end())
}

/// "FY26" for the usual year in India, and otherwise the month it ended in.
pub fn year_name(year: &Year) -> String {
    let end = year.period.end();
    match (year.currency == Currency::INR, end.month()) {
        (true, 3) => format!("FY{:02}", end.year() % 100),
        _ => end.strftime("%b %Y").to_string(),
    }
}

fn draw_years(frame: &mut Frame, area: Rect, company: &Company) {
    let Some(latest) = company.years.last() else {
        return;
    };
    let digits = company.market().digits();
    let (size, unit) = unit(latest.currency);
    let mut header = vec![Cell::from("")];
    header.extend(company.years.iter().map(|year| right(year_name(year))));
    type Take = fn(&Year) -> Option<Decimal>;
    let kinds: [(String, Take, Decimal, u32); 3] = [
        (format!("Revenue, {unit}"), |year| year.sales, size, 0),
        (format!("Net profit, {unit}"), |year| year.profit, size, 0),
        (
            format!("Diluted EPS, {}", sign(latest.currency)),
            |year| year.earnings_per_share,
            Decimal::ONE,
            2,
        ),
    ];
    let rows = kinds.into_iter().map(|(label, take, size, places)| {
        let mut cells = vec![Cell::from(label)];
        cells.extend(company.years.iter().map(|year| match take(year) {
            Some(value) => {
                let text = digits.group(value / size, places);
                let is_loss = value.is_sign_negative();
                let style = if is_loss {
                    Tone::Bad.style()
                } else {
                    theme::page()
                };
                right(Span::styled(text, style))
            }
            None => right(Span::styled("–", theme::quiet())),
        }));
        Row::new(cells)
    });
    let mut widths = vec![Constraint::Length(24)];
    widths.extend(company.years.iter().map(|_| Constraint::Fill(1)));
    let table = Table::new(rows, widths)
        .header(Row::new(header).style(theme::quiet()))
        .column_spacing(1)
        .block(panel(heading("Results by year")));
    let area = Rect {
        height: area.height.min(6),
        ..area
    };
    frame.render_widget(table, area);
}
