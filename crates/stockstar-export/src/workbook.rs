//! The Excel file: numbers are numbers and days are days, so that they can be
//! sorted, filtered and calculated with.

use rust_decimal::Decimal;
use rust_xlsxwriter::{
    Chart, ChartFormat, ChartLine, ChartType, Color, DocProperties, ExcelDateTime, Format,
    FormatAlign, FormatBorder, Workbook, Worksheet, XlsxError,
};
use stockstar_core::rating::Verdict;

use crate::{
    ExportError, NOT_ADVICE, Report, sign,
    table::{Align, Cell, Table, long_day},
    tables::{self, Statement},
};

const A4: u8 = 9;
/// In characters.
const WIDEST_TEXT: usize = 64;
const DATE: &str = "d mmm yyyy";

pub fn workbook(report: &Report) -> Result<Vec<u8>, ExportError> {
    let mut book = Workbook::new();
    let made = report.made;
    let created = ExcelDateTime::from_ymd(
        u16::try_from(made.year()).unwrap_or(1900),
        made.month().unsigned_abs(),
        made.day().unsigned_abs(),
    )?;
    book.set_properties(
        &DocProperties::new()
            .set_title(format!("{} ({})", report.name, report.symbol))
            .set_author("StockStar")
            .set_creation_datetime(&created),
    );
    let prices = tables::daily_prices(report, usize::MAX);
    summary(book.add_worksheet(), report, prices.as_ref())?;

    let assessment = report.assessment.as_ref();
    let mut sheets = vec![
        ("Rating", vec![assessment.map(tables::rating)]),
        (
            "Results",
            vec![
                tables::statement(report, Statement::Years, usize::MAX),
                tables::statement(report, Statement::Quarters, usize::MAX),
                tables::statement(report, Statement::BalanceSheet, usize::MAX),
            ],
        ),
        ("Filed values", vec![tables::filed_values(report)]),
        ("Prices", vec![prices]),
        ("Prices by year", vec![tables::price_years(report)]),
        (
            "Checks",
            vec![
                assessment.map(tables::checks),
                tables::price_checks(report),
                tables::doubtful_days(report),
                tables::sources(report),
            ],
        ),
    ];
    for (name, tables) in &mut sheets {
        let tables: Vec<Table> = tables.drain(..).flatten().collect();
        if tables.iter().all(|table| table.rows.is_empty()) {
            continue;
        }
        let sheet = book.add_worksheet();
        sheet.set_name(*name)?;
        write_tables(sheet, &tables)?;
    }
    Ok(book.save_to_buffer()?)
}

fn summary(
    sheet: &mut Worksheet,
    report: &Report,
    prices: Option<&Table>,
) -> Result<(), XlsxError> {
    sheet.set_name("Summary")?;
    page(sheet);
    sheet.set_portrait();
    sheet.set_column_width(0, 24)?;
    sheet.set_column_width(1, 20)?;
    sheet.set_column_width(2, 44)?;
    let bold = Format::new().set_bold();
    let label = grey();
    sheet.write_with_format(0, 0, &report.name, &bold.clone().set_font_size(16))?;
    sheet.write_with_format(1, 0, report.listed(), &label)?;
    let mut line = 3;
    if let Some(notice) = report.notice() {
        let red = bold.clone().set_font_color(Color::RGB(0xC0_28_1E));
        sheet.write_with_format(2, 0, notice, &red)?;
        line += 1;
    }
    if let Some(assessment) = &report.assessment {
        sheet.write_with_format(line, 0, "Rating", &label)?;
        let value = bold.clone().set_align(FormatAlign::Right);
        match &assessment.verdict {
            Verdict::Rated { stars, points, .. } => {
                let stars = usize::from(*stars).min(5);
                let shown = "★".repeat(stars) + &"☆".repeat(5 - stars);
                sheet.write_with_format(line, 1, shown, &value)?;
                line += 1;
                sheet.write_with_format(line, 0, "Points (1 to 5)", &label)?;
                write(sheet, line, 1, &Cell::Number(*points, 2), &bold)?;
            }
            Verdict::NotRated { reasons } => {
                sheet.write_with_format(line, 1, "No rating", &value)?;
                for reason in reasons {
                    sheet.write_with_format(line, 2, reason, &after_a_number(Format::new()))?;
                    line += 1;
                }
            }
        }
        line += 1;
    }
    for number in tables::key_numbers(report) {
        let unit = number
            .sign
            .map_or(String::new(), |sign| format!(" ({sign})"));
        sheet.write_with_format(line, 0, number.label + &unit, &label)?;
        write(sheet, line, 1, &number.value, &bold)?;
        sheet.write_with_format(line, 2, number.note, &after_a_number(label.clone()))?;
        line += 1;
    }
    line += 1;
    if let Some(prices) = prices.filter(|prices| prices.rows.len() > 1) {
        sheet.insert_chart(line, 0, &price_chart(prices, report)?)?;
        line += 19;
    }
    let made = format!(
        "Made by StockStar on {}. {NOT_ADVICE}",
        long_day(report.made)
    );
    sheet.write_with_format(line, 0, made, &label)?;
    sheet.write_with_format(line + 1, 0, report.sources(), &label)?;
    Ok(())
}

fn price_chart(prices: &Table, report: &Report) -> Result<Chart, XlsxError> {
    let name = format!("Closing price, {}", sign(report.market().currency()));
    // The table begins under its title, its note and an empty line.
    let first = FIRST_ROW + 1;
    let last = FIRST_ROW + prices.rows.len() as u32;
    let mut chart = Chart::new(ChartType::Line);
    chart
        .add_series()
        .set_name(&name)
        .set_categories(("Prices", first, 0, last, 0))
        .set_values(("Prices", first, 4, last, 4))
        .set_format(
            ChartFormat::new().set_line(
                ChartLine::new()
                    .set_color(Color::RGB(0x25_7D_E0))
                    .set_width(1.5),
            ),
        );
    let mut light = ChartLine::new();
    light.set_color(Color::RGB(0xE0_E0_E0)).set_width(0.75);
    chart.title().set_name(&name);
    chart.legend().set_hidden();
    chart
        .x_axis()
        .set_date_axis(true)
        .set_num_format("mmm yyyy")
        .set_major_unit(1)
        .set_major_unit_date_type(rust_xlsxwriter::ChartAxisDateUnitType::Years);
    chart
        .y_axis()
        .set_num_format("#,##0.##")
        .set_major_gridlines_line(&light);
    chart.set_width(640).set_height(350);
    Ok(chart)
}

/// The line of the column titles in a sheet that holds one table.
const FIRST_ROW: u32 = 3;

fn write_tables(sheet: &mut Worksheet, tables: &[Table]) -> Result<(), XlsxError> {
    page(sheet);
    let bold = Format::new().set_bold();
    let mut widths: Vec<usize> = Vec::new();
    let mut line = 0;
    for table in tables {
        sheet.write_with_format(line, 0, table.title, &bold.clone().set_font_size(13))?;
        sheet.write_with_format(line + 1, 0, &table.note, &grey())?;
        line += FIRST_ROW;
        let head = line;
        for (index, column) in table.columns.iter().enumerate() {
            let format =
                aligned(bold.clone(), column.align, index).set_border_bottom(FormatBorder::Thin);
            sheet.write_with_format(line, index as u16, &column.title, &format)?;
            let texts = table
                .rows
                .iter()
                .map(|row| row.cells[index].to_text(table.digits).chars().count());
            // A filter button needs some room beside the title.
            let width = texts.fold(column.title.chars().count() + 3, usize::max);
            let width = if column.wraps {
                width.min(WIDEST_TEXT)
            } else {
                width
            };
            match widths.get_mut(index) {
                Some(widest) => *widest = width.max(*widest),
                None => widths.push(width),
            }
        }
        for row in &table.rows {
            line += 1;
            for (index, (cell, column)) in row.cells.iter().zip(&table.columns).enumerate() {
                let mut format =
                    aligned(Format::new(), column.align, index).set_align(FormatAlign::Top);
                if row.strong {
                    format = format.set_bold();
                }
                if column.wraps {
                    format = format.set_text_wrap();
                }
                write(sheet, line, index as u16, cell, &format)?;
            }
        }
        if let [table] = tables {
            sheet.set_freeze_panes(head + 1, 1)?;
            sheet.set_repeat_rows(head, head)?;
            if table.rows.len() > 20 {
                sheet.autofilter(head, 0, line, table.columns.len().saturating_sub(1) as u16)?;
            }
        } else {
            sheet.set_freeze_panes(0, 1)?;
        }
        line += 3;
    }
    for (index, width) in widths.into_iter().enumerate() {
        sheet.set_column_width(index as u16, width as f64 + 2.5)?;
    }
    Ok(())
}

fn write(
    sheet: &mut Worksheet,
    line: u32,
    column: u16,
    cell: &Cell,
    format: &Format,
) -> Result<(), XlsxError> {
    let format = format.clone();
    match cell {
        Cell::Empty => return Ok(()),
        Cell::Text(text) => sheet.write_with_format(line, column, text, &format)?,
        Cell::Day(day) => {
            sheet.write_with_format(line, column, day, &format.set_num_format(DATE))?
        }
        Cell::Count(count) => {
            let format = format.set_num_format("#,##0");
            sheet.write_with_format(line, column, Decimal::from(*count), &format)?
        }
        Cell::Number(value, places) => {
            let decimals = "0".repeat(*places as usize);
            let format = format.set_num_format(format!("#,##0.{decimals}").trim_end_matches('.'));
            sheet.write_with_format(line, column, *value, &format)?
        }
        Cell::Percent(value) => {
            let part = *value / Decimal::ONE_HUNDRED;
            sheet.write_with_format(line, column, part, &format.set_num_format("0.00%"))?
        }
        Cell::Times(value) => {
            sheet.write_with_format(line, column, *value, &format.set_num_format("0.00\"x\""))?
        }
    };
    Ok(())
}

fn aligned(format: Format, align: Align, column: usize) -> Format {
    match align {
        Align::Right => format.set_align(FormatAlign::Right),
        Align::Left if column > 0 => after_a_number(format),
        Align::Left => format.set_align(FormatAlign::Left),
    }
}

/// Text with a little space on its left, so that it does not touch the number
/// before it.
fn after_a_number(format: Format) -> Format {
    format.set_align(FormatAlign::Left).set_indent(1)
}

fn grey() -> Format {
    Format::new().set_font_color(Color::RGB(0x66_66_66))
}

/// Prints on A4, as wide as the page.
fn page(sheet: &mut Worksheet) {
    sheet.set_paper_size(A4);
    sheet.set_landscape();
    sheet.set_print_fit_to_pages(1, 0);
    sheet.set_footer("&L&A&RPage &P of &N");
}
