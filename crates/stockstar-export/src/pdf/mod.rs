//! The PDF: a few A4 pages to read or print.

mod chart;
mod fonts;
mod page;

use fonts::{Fonts, Weight};
use krilla::{
    Document,
    color::rgb,
    geom::{Path, PathBuilder, Point},
    metadata::{DateTime, Metadata},
    num::NormalizedF32,
    page::PageSettings,
    paint::{Fill, FillRule, LineCap, LineJoin, Stroke},
    surface::Surface,
};
use page::{GREY, HEIGHT, INK, LEFT, LINE, Mark, Pages, RED, RIGHT, Rgb, WIDTH, YELLOW};
use stockstar_core::{
    Digits,
    rating::{Verdict, since_last_jump},
};

use crate::{
    ExportError, NOT_ADVICE, Report,
    table::{Cell, long_day},
    tables::{self, KeyNumber, Statement},
};

/// How much the PDF shows of the results and prices. Excel and CSV have all.
const COLUMNS: usize = 5;
const DAYS: usize = 25;
const DAYS_IN_DOUBT: usize = 12;

pub fn pdf(report: &Report) -> Result<Vec<u8>, ExportError> {
    let fonts = Fonts::load().ok_or_else(|| failed("the font cannot be read"))?;
    let pages = lay_out(report, &fonts);
    let made = report.made;
    let created = DateTime::new(u16::try_from(made.year()).unwrap_or_default())
        .month(made.month().unsigned_abs())
        .day(made.day().unsigned_abs());
    let mut document = Document::new();
    document.set_metadata(
        Metadata::new()
            .title(format!("{} ({})", report.name, report.symbol))
            .language("en".into())
            .creator("StockStar".into())
            .creation_date(created),
    );
    let size = PageSettings::from_wh(WIDTH, HEIGHT).ok_or_else(|| failed("the page size"))?;
    for marks in &pages {
        let mut page = document.start_page_with(size.clone());
        let mut surface = page.surface();
        for mark in marks {
            draw(&mut surface, &fonts, mark);
        }
        surface.finish();
        page.finish();
    }
    document
        .finish()
        .map_err(|error| failed(&format!("{error:?}")))
}

fn failed(reason: &str) -> ExportError {
    ExportError::Pdf(reason.to_owned())
}

fn lay_out(report: &Report, fonts: &Fonts) -> Vec<Vec<Mark>> {
    let mut pages = Pages::new(fonts);
    title(&mut pages, report);
    if let Some(notice) = report.notice() {
        pages.paragraph(notice, 8.5, RED);
    }
    key_numbers(&mut pages, &tables::key_numbers(report), report.digits());
    let (bars, _) = since_last_jump(&report.prices, report.market());
    chart::draw(&mut pages, bars, report.market());
    if let Some(assessment) = &report.assessment {
        if let Verdict::NotRated { reasons } = &assessment.verdict {
            pages.heading("Why there is no rating", 40.0);
            for reason in reasons {
                pages.paragraph(&format!("•  {reason}"), 8.5, INK);
            }
        }
        if assessment
            .factors
            .iter()
            .any(|factor| !factor.scores.is_empty())
        {
            pages.table(&tables::rating(assessment));
        }
    }
    let results = [
        tables::statement(report, Statement::Years, COLUMNS),
        tables::statement(report, Statement::Quarters, COLUMNS),
        tables::statement(report, Statement::BalanceSheet, COLUMNS),
    ];
    for table in results.iter().flatten() {
        pages.table(table);
    }
    let prices = [
        tables::price_years(report),
        tables::daily_prices(report, DAYS),
    ];
    for table in prices.iter().flatten() {
        pages.table(table);
    }
    if let Some(assessment) = &report.assessment {
        pages.table(&tables::checks(assessment));
    }
    if let Some(table) = tables::price_checks(report) {
        pages.table(&table);
    }
    if let Some(mut table) = tables::doubtful_days(report) {
        if table.rows.len() > DAYS_IN_DOUBT {
            table.note = format!(
                "The latest {DAYS_IN_DOUBT} of {}; the Excel file lists all of them.",
                table.rows.len()
            );
            table.rows.truncate(DAYS_IN_DOUBT);
        }
        pages.table(&table);
    }
    if let Some(table) = tables::sources(report) {
        pages.table(&table);
    }
    frame(&mut pages, report);
    pages.pages
}

fn title(pages: &mut Pages, report: &Report) {
    pages.y += 14.0;
    let stars_width = 5.0 * 19.0;
    let name_width = RIGHT - LEFT - stars_width - 20.0;
    let top = pages.y;
    for line in fonts_wrap(pages, &report.name, name_width) {
        pages.text(LEFT, &line, 18.0, Weight::Bold, INK);
        pages.y += 21.0;
    }
    pages.y -= 5.0;
    pages.text(LEFT, &report.listed(), 9.0, Weight::Regular, GREY);
    let below = pages.y;

    let verdict = report
        .assessment
        .as_ref()
        .map(|a| (&a.verdict, tables::verdict(a)));
    let count = match verdict {
        Some((Verdict::Rated { stars, .. }, _)) => Some(*stars),
        _ => None,
    };
    if let Some(count) = count {
        for index in 0..5_u8 {
            let x = RIGHT - 9.0 - f32::from(4 - index) * 19.0;
            pages.draw(Mark::Shape {
                points: star(x, top - 6.0, 9.0),
                color: if index < count { YELLOW } else { LINE },
                opacity: 1.0,
            });
        }
    }
    let words = match &verdict {
        Some((Verdict::Rated { points, .. }, _)) => {
            let measures = report.assessment.as_ref().and_then(tables::measures);
            format!(
                "{} of 5 points{}",
                Cell::Number(*points, 2).to_text(report.digits()),
                measures.map_or(String::new(), |measures| format!(", {measures}"))
            )
        }
        Some(_) => "No rating".to_owned(),
        None => "No results stored, so no rating".to_owned(),
    };
    pages.y = if count.is_some() {
        top + 16.0
    } else {
        top - 2.0
    };
    pages.text_to(RIGHT, &words, 9.0, Weight::Regular, GREY);
    pages.y = below + 10.0;
    pages.rule(pages.y, 0.8, GREY);
}

fn fonts_wrap(pages: &Pages, text: &str, width: f32) -> Vec<String> {
    pages.fonts.wrap(text, 18.0, Weight::Bold, width)
}

/// Up to eight numbers in two rows of four.
fn key_numbers(pages: &mut Pages, numbers: &[KeyNumber], digits: Digits) {
    let width = (RIGHT - LEFT) / 4.0;
    for row in numbers.chunks(4) {
        let top = pages.y;
        for (index, number) in row.iter().enumerate() {
            let x = LEFT + width * index as f32;
            let sign = number
                .sign
                .as_ref()
                .map_or(String::new(), |sign| format!("{sign} "));
            pages.y = top + 18.0;
            pages.text(x, &number.label, 8.0, Weight::Regular, GREY);
            pages.y += 16.0;
            let value = sign + &number.value.to_text(digits);
            let size = pages
                .fonts
                .fitting(&value, 13.0, Weight::Bold, width - 12.0);
            pages.text(x, &value, size, Weight::Bold, INK);
            pages.y += 11.0;
            pages.text(x, &number.note, 7.5, Weight::Regular, GREY);
        }
        pages.y = top + 48.0;
    }
}

/// The name at the top of later pages, and the line at the bottom of all.
fn frame(pages: &mut Pages, report: &Report) {
    let count = pages.pages.len();
    let name = format!("{} ({})", report.name, report.symbol);
    let mut lines = pages
        .fonts
        .wrap(&name, 7.5, Weight::Regular, RIGHT - LEFT - 12.0)
        .into_iter();
    let mut name = lines.next().unwrap_or_default();
    if lines.next().is_some() {
        name.push_str(" …");
    }
    for index in 0..count {
        let text = |x: f32, y: f32, text: String| Mark::Text {
            x,
            y,
            size: 7.5,
            weight: Weight::Regular,
            color: GREY,
            text,
        };
        let number = format!("Page {} of {count}", index + 1);
        let right = RIGHT - pages.fonts.width(&number, 7.5, Weight::Regular);
        let y = HEIGHT - 30.0;
        let made = format!(
            "Made by StockStar on {}. {NOT_ADVICE}",
            long_day(report.made)
        );
        let page = &mut pages.pages[index];
        page.push(text(LEFT, y, made));
        page.push(text(right, y, number));
        page.push(text(LEFT, y + 10.0, report.sources()));
        if index > 0 {
            page.push(text(LEFT, 42.0, name.clone()));
            page.push(Mark::Line {
                points: vec![(LEFT, 48.0), (RIGHT, 48.0)],
                width: 0.4,
                color: LINE,
            });
        }
    }
}

fn star(x: f32, y: f32, radius: f32) -> Vec<(f32, f32)> {
    let point = |step: u8| {
        let length = if step.is_multiple_of(2) {
            radius
        } else {
            radius * 0.45
        };
        let angle = f32::from(step) * std::f32::consts::PI / 5.0;
        (x + length * angle.sin(), y - length * angle.cos())
    };
    (0..10).map(point).collect()
}

fn draw(surface: &mut Surface, fonts: &Fonts, mark: &Mark) {
    match mark {
        Mark::Text {
            x,
            y,
            size,
            weight,
            color,
            text,
        } => {
            let face = fonts.face(*weight);
            let (text, glyphs) = face.lay_out(text);
            fill(surface, *color, 1.0);
            surface.draw_glyphs(
                Point::from_xy(*x, *y),
                &glyphs,
                face.font.clone(),
                &text,
                *size,
                false,
            );
        }
        Mark::Line {
            points,
            width,
            color,
        } => {
            surface.set_fill(None);
            surface.set_stroke(Some(Stroke {
                paint: paint(*color),
                width: *width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            }));
            if let Some(path) = path(points, false) {
                surface.draw_path(&path);
            }
        }
        Mark::Shape {
            points,
            color,
            opacity,
        } => {
            fill(surface, *color, *opacity);
            if let Some(path) = path(points, true) {
                surface.draw_path(&path);
            }
        }
    }
}

fn paint((red, green, blue): Rgb) -> krilla::paint::Paint {
    rgb::Color::new(red, green, blue).into()
}

fn fill(surface: &mut Surface, color: Rgb, opacity: f32) {
    surface.set_stroke(None);
    surface.set_fill(Some(Fill {
        paint: paint(color),
        opacity: NormalizedF32::new(opacity).unwrap_or(NormalizedF32::ONE),
        rule: FillRule::default(),
    }));
}

fn path(points: &[(f32, f32)], closed: bool) -> Option<Path> {
    let mut builder = PathBuilder::new();
    let ((x, y), rest) = points.split_first()?;
    builder.move_to(*x, *y);
    for (x, y) in rest {
        builder.line_to(*x, *y);
    }
    if closed {
        builder.close();
    }
    builder.finish()
}

/// Checks that all text stays on the page and that no two texts touch.
#[cfg(test)]
pub fn check_layout(report: &Report) {
    let fonts = Fonts::load().unwrap();
    for (number, marks) in lay_out(report, &fonts).iter().enumerate() {
        let mut texts = Vec::new();
        for mark in marks {
            match mark {
                Mark::Text {
                    x,
                    y,
                    size,
                    weight,
                    text,
                    ..
                } if !text.is_empty() => {
                    let end = x + fonts.width(text, *size, *weight);
                    let inside = *x >= LEFT - 0.1 && end <= RIGHT + 0.1;
                    assert!(inside, "page {}: {text} from {x} to {end}", number + 1);
                    assert!((30.0..HEIGHT - 15.0).contains(y), "{text} at {y}");
                    texts.push((*x, end, y - size * 0.7, *y, text));
                }
                Mark::Text { .. } => {}
                Mark::Line { points, .. } | Mark::Shape { points, .. } => {
                    let inside = |(x, y): &(f32, f32)| {
                        (LEFT - 6.0..RIGHT + 6.0).contains(x) && (0.0..HEIGHT).contains(y)
                    };
                    assert!(points.iter().all(inside), "{points:?}");
                }
            }
        }
        for (index, a) in texts.iter().enumerate() {
            for b in &texts[index + 1..] {
                let apart = a.1 <= b.0 || b.1 <= a.0 || a.3 <= b.2 || b.3 <= a.2;
                assert!(apart, "page {}: {:?} touches {:?}", number + 1, a, b);
            }
        }
    }
}
