use rust_decimal::Decimal;
use stockstar_core::rating::{Assessment, Verdict};

use crate::{
    ExportError, Report,
    table::{Cell, Table},
    tables,
};

/// The CSV files with their content, each with a word for its name. They hold
/// exact values without separators, and days as 2026-03-31.
pub fn csv_files(report: &Report) -> Result<Vec<(&'static str, Vec<u8>)>, ExportError> {
    let mut files = Vec::new();
    if let Some(table) = tables::daily_prices(report, usize::MAX) {
        files.push(("prices", write(&table)?));
    }
    if let Some(table) = tables::filed_values(report) {
        files.push(("results", write(&table)?));
    }
    if let Some(assessment) = &report.assessment {
        files.push(("rating", rating(assessment)?));
    }
    Ok(files)
}

fn write(table: &Table) -> Result<Vec<u8>, ExportError> {
    let titles = table.columns.iter().map(|column| column.title.as_str());
    let titles = titles.map(|title| match title {
        "Change" => "Change %",
        title => title,
    });
    let rows = table.rows.iter().map(|row| row.cells.as_slice());
    records(titles, rows)
}

/// The verdict, the measures and the checks below each other.
fn rating(assessment: &Assessment) -> Result<Vec<u8>, ExportError> {
    let (value, points) = match &assessment.verdict {
        Verdict::Rated { stars, points, .. } => (
            Cell::Count(u64::from(*stars)),
            Cell::Number(points.round_dp(2), 2),
        ),
        Verdict::NotRated { .. } => (Cell::text("No rating"), Cell::Empty),
    };
    let mut rows = vec![[
        Cell::text("Verdict"),
        Cell::text("Stars"),
        value,
        Cell::Empty,
        points,
        Cell::Empty,
    ]];
    if let Verdict::NotRated { reasons } = &assessment.verdict {
        for reason in reasons {
            let mut row = [const { Cell::Empty }; 6];
            row[0] = Cell::text("Reason");
            row[5] = Cell::text(reason.clone());
            rows.push(row);
        }
    }
    for factor in &assessment.factors {
        let points = factor
            .points
            .map(|points| Cell::Number(points.round_dp(2), 2));
        rows.push([
            Cell::text("Factor"),
            Cell::text(factor.factor.label()),
            Cell::Empty,
            Cell::Empty,
            points.unwrap_or(Cell::Empty),
            Cell::Text(format!("weight {}%", factor.factor.weight())),
        ]);
        for score in &factor.scores {
            let value = tables::reading(score);
            let unit = match value {
                Cell::Percent(_) => "%",
                Cell::Times(_) => "times",
                Cell::Text(_) => "years",
                _ => "",
            };
            rows.push([
                Cell::text("Measure"),
                Cell::text(score.measure.label()),
                value,
                Cell::text(unit),
                Cell::Count(u64::from(score.points)),
                Cell::text(factor.factor.label()),
            ]);
        }
    }
    for left in &assessment.left_out {
        rows.push([
            Cell::text("Left out"),
            Cell::text(left.measure.label()),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::text(left.because.clone()),
        ]);
    }
    for check in &assessment.checks {
        rows.push([
            Cell::text("Check"),
            Cell::text(check.kind.label()),
            Cell::text(check.state.label()),
            Cell::Empty,
            Cell::Empty,
            Cell::text(check.detail.clone()),
        ]);
    }
    let titles = ["Part", "Name", "Value", "Unit", "Points", "Detail"];
    records(titles.into_iter(), rows.iter().map(|row| row.as_slice()))
}

fn records<'a>(
    titles: impl Iterator<Item = &'a str>,
    rows: impl Iterator<Item = &'a [Cell]>,
) -> Result<Vec<u8>, ExportError> {
    // Windows line ends, as the standard for CSV says.
    let mut out = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(Vec::new());
    out.write_record(titles)?;
    for row in rows {
        out.write_record(row.iter().map(field))?;
    }
    out.into_inner()
        .map_err(|error| ExportError::Csv(error.into_error().into()))
}

fn field(cell: &Cell) -> String {
    let plain = |value: &Decimal| value.normalize().to_string();
    match cell {
        Cell::Empty => String::new(),
        Cell::Text(text) => harmless(text),
        Cell::Day(day) => day.to_string(),
        Cell::Count(count) => count.to_string(),
        Cell::Number(value, _) => plain(value),
        Cell::Percent(value) | Cell::Times(value) => plain(&value.round_dp(4)),
    }
}

/// Excel runs text that starts like a formula, and names come from files. A
/// quotation mark in front stops that.
fn harmless(text: &str) -> String {
    if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_exact_and_formulas_are_harmless() {
        let number = |raw: &str| Cell::Number(raw.parse().unwrap(), 2);
        let rows = [vec![
            Cell::text("=1+1"),
            Cell::text("Tata, \"Sons\""),
            number("-1234567.890"),
            Cell::Day("2026-03-31".parse().unwrap()),
            Cell::Count(1_000_000),
        ]];
        let titles = ["a", "b", "c", "d", "e"].into_iter();
        let bytes = records(titles, rows.iter().map(Vec::as_slice)).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "a,b,c,d,e\r\n'=1+1,\"Tata, \"\"Sons\"\"\",-1234567.89,2026-03-31,1000000\r\n"
        );
    }
}
