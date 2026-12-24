//! The fifth screen: where every number came from, and which checks failed.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState, Wrap},
};
use stockstar_core::{DateOrigin, Market, SourceKind, rating::CheckState};

use super::{
    company::Company,
    mouse::{Spots, below_header},
    theme::{self, Tone, heading, panel, right},
};
use crate::format::amount;

pub fn draw(
    frame: &mut Frame,
    area: Rect,
    company: &Company,
    table: &mut TableState,
    spots: &mut Spots,
) {
    let checks = company.assessment.as_ref();
    let checks = checks.map_or(0, |a| a.checks.len() + a.left_out.len());
    let checks = match u16::try_from(checks).unwrap_or(0) {
        0 => 0,
        // In a small window the figures need the room more.
        count => (count + 2).min(area.height.saturating_sub(17).max(3)),
    };
    let detail = if area.width >= 125 || area.height < 20 {
        4
    } else {
        5
    };
    let [checks, prices, figures, detail] = Layout::vertical([
        Constraint::Length(checks),
        Constraint::Length(4),
        Constraint::Fill(1),
        Constraint::Length(detail),
    ])
    .areas(area);
    if checks.height > 0 {
        draw_checks(frame, checks, company);
    }
    draw_prices(frame, prices, company);
    draw_figures(frame, figures, company, table, spots);
    draw_detail(frame, detail, company, table.selected());
}

fn draw_checks(frame: &mut Frame, area: Rect, company: &Company) {
    let checks = company.assessment.iter().flat_map(|a| &a.checks);
    let mut checks: Vec<_> = checks.collect();
    let count = checks.len();
    let passed = checks
        .iter()
        .filter(|check| check.state == CheckState::Passed);
    let passed = passed.count();
    // Trouble first, because a small screen does not show all of them.
    checks.sort_by_key(|check| match check.state {
        CheckState::Failed => 0,
        CheckState::Flagged => 1,
        CheckState::NotChecked => 2,
        CheckState::Passed => 3,
    });
    let lines = checks.into_iter().map(|check| {
        let tone = match check.state {
            CheckState::Passed => Tone::Good,
            CheckState::Flagged => Tone::Middling,
            CheckState::Failed => Tone::Bad,
            CheckState::NotChecked => Tone::Neutral,
        };
        let line = Line::from(vec![
            Span::styled(format!("● {:<12}", check.state.label()), tone.style()),
            Span::from(format!("{:<24}", check.kind.label())).bold(),
            Span::styled(check.detail.as_str(), theme::quiet()),
        ]);
        theme::fit(line, area.width.saturating_sub(4))
    });
    let left_out = company.assessment.iter().flat_map(|a| &a.left_out);
    let left_out = left_out.map(|left| {
        let line = Line::from(vec![
            Span::styled("● left out    ", Tone::Middling.style()),
            Span::from(format!("{:<24}", left.measure.label())).bold(),
            Span::styled(left.because.as_str(), theme::quiet()),
        ]);
        theme::fit(line, area.width.saturating_sub(4))
    });
    let lines = left_out.chain(lines);
    let mut title = heading(format!("Checks of {}", company.name()));
    title.push_span(Span::styled(
        format!("  {passed} of {count} passed"),
        theme::quiet(),
    ));
    let text = Paragraph::new(lines.collect::<Vec<_>>());
    frame.render_widget(text.block(panel(title)), area);
}

fn draw_prices(frame: &mut Frame, area: Rect, company: &Company) {
    let block = panel(heading("Prices"));
    let Some(history) = &company.history else {
        let text = Line::styled("None are stored; r fetches them", theme::quiet());
        frame.render_widget(Paragraph::new(text).block(block), area);
        return;
    };
    let source = history.source.map_or("unknown", SourceKind::label);
    let days = company.market().digits().group(history.days.into(), 0);
    let first = format!(
        "{source}: {days} days, asked for from {} to {}",
        history.asked_from.strftime("%d %b %Y"),
        history.asked_to.strftime("%d %b %Y")
    );
    let second = match company.market() {
        Market::India => "BSE",
        Market::UnitedStates => "DoltHub",
    };
    let compared = match history.source {
        Some(SourceKind::DoltHub) => "Not compared with a second source".to_owned(),
        Some(SourceKind::TwelveData) if history.compared_days == 0 => {
            "Not compared with DoltHub yet".to_owned()
        }
        Some(SourceKind::UpstoxBse) => "BSE is the only exchange with this share".to_owned(),
        _ => {
            let compared = company
                .market()
                .digits()
                .group(history.compared_days.into(), 0);
            format!("{compared} days compared with the price on {second}")
        }
    };
    let trouble = format!(
        "; {} held back, {} far from {second}, {} without trading",
        history.held.len(),
        history.disputed.len(),
        history.missing_days
    );
    let lines = vec![
        Line::from(first),
        Line::styled(compared + &trouble, theme::quiet()),
    ];
    let lines: Vec<Line> = lines
        .into_iter()
        .map(|line| theme::fit(line, area.width.saturating_sub(4)))
        .collect();
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_figures(
    frame: &mut Frame,
    area: Rect,
    company: &Company,
    table: &mut TableState,
    spots: &mut Spots,
) {
    let mut title = heading("Where each figure came from");
    if let Some(basis) = company.basis {
        title.push_span(Span::styled(format!("  {basis}"), theme::quiet()));
    }
    if let Some(service) = &company.service {
        let from = format!("  from {}, not the official filings", service.source);
        title.push_span(Span::styled(from, theme::gold()));
    }
    let block = panel(title);
    let rows_area = below_header(block.inner(area), 1);
    if company.figures.is_empty() {
        let text = Line::styled("No figures are stored", theme::quiet());
        frame.render_widget(Paragraph::new(text).block(block), area);
        return;
    }
    let is_wide = area.width >= 110;
    let rows = company.figures.iter().map(|stored| {
        let figure = &stored.figure;
        let mut cells = vec![
            Cell::from(Span::from(figure.metric.label()).bold()),
            Span::styled(figure.period.title(), theme::quiet()).into(),
            right(amount(figure)),
        ];
        if is_wide {
            let filed = stored.filed.date.strftime("%d %b %Y");
            cells.push(match stored.filed.origin {
                DateOrigin::Fetched => format!("  {filed}").into(),
                _ => format!("  {filed}, v{}", stored.version).into(),
            });
            cells.push(Span::styled(stored.file_name.as_str(), theme::quiet()).into());
        }
        Row::new(cells)
    });
    let mut names = vec![Cell::from("Figure"), "Period".into(), right("Value")];
    let mut widths = vec![
        Constraint::Length(33),
        Constraint::Length(22),
        Constraint::Min(18),
    ];
    if is_wide {
        let known = match company.service {
            Some(_) => "  Fetched",
            None => "  Filed",
        };
        names.extend([known.into(), "File".into()]);
        widths.extend([Constraint::Length(18), Constraint::Fill(1)]);
    }
    let list = Table::new(rows, widths)
        .header(Row::new(names).style(theme::quiet()))
        .column_spacing(1)
        .row_highlight_style(theme::picked())
        .block(block);
    let row = table.selected().unwrap_or(0).min(company.figures.len() - 1);
    table.select(Some(row));
    frame.render_stateful_widget(list, area, table);
    spots.add_rows(rows_area, 1, table.offset(), company.figures.len(), 0);
}

fn draw_detail(frame: &mut Frame, area: Rect, company: &Company, row: Option<usize>) {
    let block = panel(heading("The picked figure"));
    let Some(stored) = row.and_then(|row| company.figures.get(row)) else {
        frame.render_widget(block, area);
        return;
    };
    let lines = vec![
        Line::from(format!(
            "{} {}, as {}",
            stored.file_name,
            match stored.filed.origin {
                DateOrigin::Fetched => format!("fetched {}", stored.filed.date),
                _ => format!("filed {}, version {}", stored.filed.date, stored.version),
            },
            stored.figure.tag
        )),
        Line::styled(
            format!(
                "{}, imported {}, SHA-256 {}",
                stored.standard,
                stored.fetched_at.strftime("%Y-%m-%d"),
                stored.sha256
            ),
            theme::quiet(),
        ),
    ];
    let text = Paragraph::new(lines).wrap(Wrap { trim: true });
    frame.render_widget(text.block(block), area);
}
