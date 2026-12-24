//! The fourth screen: the results that are stored, and those that are missing.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState, Wrap},
};
use stockstar_core::{HeldFact, Market};
use stockstar_store::StoredFiling;

use super::{
    Beyond,
    company::Company,
    mouse::{Spots, below_header},
    theme::{self, Tone, heading, panel, right},
    words::on_service,
};

pub fn draw(
    frame: &mut Frame,
    area: Rect,
    company: &Company,
    beyond: &Beyond,
    table: &mut TableState,
    spots: &mut Spots,
) {
    let service = on_service(company, beyond);
    let needed = match company.quarters.len() {
        0 => 0,
        count => u16::try_from(count).unwrap_or(0) + 3 + u16::from(service.is_some()),
    };
    // The list goes first when the window is small.
    let detail = match area.height.saturating_sub(needed) {
        0..12 => 0,
        12..16 => 5,
        _ => 8,
    };
    let [needs, list, detail] = Layout::vertical([
        Constraint::Length(needed),
        Constraint::Fill(1),
        Constraint::Length(detail),
    ])
    .areas(area);
    if needed > 0 {
        draw_needed(frame, needs, company, service);
    }
    draw_list(frame, list, company, table, spots);
    let picked = table.selected().and_then(|row| company.filings.get(row));
    draw_detail(frame, detail, company, picked);
}

fn draw_needed(frame: &mut Frame, area: Rect, company: &Company, service: Option<(Tone, String)>) {
    let mut lines = Vec::new();
    for (end, stored) in &company.quarters {
        let quarter = end.strftime("Quarter to %d %B %Y").to_string();
        let (mark, tone, text) = match stored {
            Some((basis, filed)) => {
                let filed = filed.strftime("%d %b %Y");
                ("✓ ", Tone::Good, format!("stored, {basis}, filed {filed}"))
            }
            None => ("✗ ", Tone::Bad, "missing".to_owned()),
        };
        let line = Line::from(vec![
            Span::styled(mark, tone.style()),
            Span::from(format!("{quarter:<30}")),
            Span::styled(text, tone.style()),
        ]);
        lines.push(theme::fit(line, area.width.saturating_sub(4)));
    }
    lines.push(if company.pages.is_empty() {
        Line::styled("Everything a rating needs is stored", theme::quiet())
    } else {
        let text = "o opens the page of the exchange with the files; 6 imports them";
        Line::styled(text, theme::gold())
    });
    if let Some((tone, text)) = service {
        let line = Line::styled(text, tone.style());
        lines.push(theme::fit(line, area.width.saturating_sub(4)));
    }
    let title = heading(format!(
        "Results that a rating of {} needs",
        company.listing.symbol
    ));
    frame.render_widget(Paragraph::new(lines).block(panel(title)), area);
}

fn draw_list(
    frame: &mut Frame,
    area: Rect,
    company: &Company,
    table: &mut TableState,
    spots: &mut Spots,
) {
    let block = panel(heading(format!("Stored filings of {}", company.name())));
    let rows_area = below_header(block.inner(area), 1);
    if company.filings.is_empty() {
        let text = match company.market() {
            Market::India => "None yet",
            Market::UnitedStates => "None yet; r fetches them from the SEC",
        };
        let mut lines = vec![Line::styled(text, theme::quiet())];
        let held = company.service.iter().flat_map(|service| &service.held);
        lines.extend(held.map(held_line));
        let text = Paragraph::new(lines).wrap(Wrap { trim: true });
        frame.render_widget(text.block(block), area);
        return;
    }
    // What a narrow window has no room for is left out, column by column.
    let (has_audit, has_file) = (area.width >= 76, area.width >= 90);
    let rows = company.filings.iter().map(|filing| {
        let mut cells = vec![
            Cell::from(Span::from(filing.period.end().strftime("%d %b %Y").to_string()).bold()),
            filing.basis.to_string().into(),
            filing.filed.date.strftime("%d %b %Y").to_string().into(),
            right(filing.version.to_string()),
        ];
        if has_audit {
            cells.push(right(filing.figures.to_string()));
        }
        cells.push(match filing.held.len() {
            0 => right(Span::styled("0", theme::quiet())),
            count => right(Span::styled(count.to_string(), theme::gold())),
        });
        if has_audit {
            cells.push(format!(" {}", audited(filing)).into());
        }
        if has_file {
            cells.push(Span::styled(filing.file_name.as_str(), theme::quiet()).into());
        }
        Row::new(cells)
    });
    let mut columns = vec![
        (Cell::from("Period to"), Constraint::Length(11)),
        ("Basis".into(), Constraint::Length(12)),
        ("Filed on".into(), Constraint::Length(11)),
        (right("Version"), Constraint::Length(7)),
    ];
    if has_audit {
        columns.push((right("Figures"), Constraint::Length(7)));
    }
    columns.push((right("Held back"), Constraint::Length(9)));
    if has_audit {
        columns.push((" Audit".into(), Constraint::Length(11)));
    }
    if has_file {
        columns.push(("File".into(), Constraint::Fill(1)));
    }
    let (names, widths): (Vec<Cell>, Vec<Constraint>) = columns.into_iter().unzip();
    let list = Table::new(rows, widths)
        .header(Row::new(names).style(theme::quiet()))
        .column_spacing(1)
        .row_highlight_style(theme::picked())
        .block(block);
    let row = table.selected().unwrap_or(0).min(company.filings.len() - 1);
    table.select(Some(row));
    frame.render_stateful_widget(list, area, table);
    spots.add_rows(rows_area, 1, table.offset(), company.filings.len(), 0);
}

fn audited(filing: &StoredFiling) -> &'static str {
    match filing.audited {
        Some(true) => "audited",
        Some(false) => "unaudited",
        None => "not stated",
    }
}

fn draw_detail(frame: &mut Frame, area: Rect, company: &Company, filing: Option<&StoredFiling>) {
    if area.height == 0 {
        return;
    }
    let block = panel(heading("The picked filing"));
    let Some(filing) = filing else {
        frame.render_widget(block, area);
        return;
    };
    let quiet = |text: String| Line::styled(text, theme::quiet());
    let (file, id) = match company.market() {
        Market::India => ("File", "ISIN"),
        Market::UnitedStates => ("SEC filing", "company"),
    };
    let mut lines = vec![
        Line::from(format!("{file} {}", filing.file_name)),
        quiet(format!(
            "{}; filing date {}; {id} {}",
            filing.standard, filing.filed.origin, filing.isin_origin
        )),
        quiet(format!(
            "Imported {}, SHA-256 {}",
            filing.fetched_at.strftime("%Y-%m-%d %H:%M UTC"),
            filing.sha256
        )),
    ];
    lines.extend(filing.held.iter().map(held_line));
    let text = Paragraph::new(lines).wrap(Wrap { trim: true });
    frame.render_widget(text.block(block), area);
}

fn held_line(held: &HeldFact) -> Line<'static> {
    Line::from(vec![
        Span::styled("Held back: ", theme::gold()),
        format!("{}: {}", held.metric.label(), held.reason).into(),
    ])
}
