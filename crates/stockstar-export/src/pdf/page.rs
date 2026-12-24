//! Places text and tables on pages from top to bottom.

use super::fonts::{Fonts, Weight};
use crate::table::{Align, Row, Table};

/// A4 in points.
pub const WIDTH: f32 = 595.28;
pub const HEIGHT: f32 = 841.89;
pub const LEFT: f32 = 42.0;
pub const RIGHT: f32 = WIDTH - LEFT;
const TOP: f32 = 42.0;
/// Later pages have the company's name at the top.
const TOP_LATER: f32 = 66.0;
const BOTTOM: f32 = HEIGHT - 54.0;

pub type Rgb = (u8, u8, u8);
pub const INK: Rgb = (25, 25, 25);
pub const GREY: Rgb = (102, 102, 102);
pub const LINE: Rgb = (224, 224, 224);
pub const BLUE: Rgb = (37, 125, 224);
pub const ORANGE: Rgb = (244, 114, 48);
pub const YELLOW: Rgb = (242, 166, 0);
pub const RED: Rgb = (192, 40, 30);

const TEXT: f32 = 8.5;
const SMALLEST: f32 = 3.0;
const ROW: f32 = 14.5;
const LINE_HEIGHT: f32 = 11.0;
/// The space between two columns.
const GAP: f32 = 12.0;

/// Something that is drawn. All places are in points from the top left corner.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// `y` is the line that the letters stand on.
    Text {
        x: f32,
        y: f32,
        size: f32,
        weight: Weight,
        color: Rgb,
        text: String,
    },
    Line {
        points: Vec<(f32, f32)>,
        width: f32,
        color: Rgb,
    },
    Shape {
        points: Vec<(f32, f32)>,
        color: Rgb,
        opacity: f32,
    },
}

pub struct Pages<'a> {
    pub fonts: &'a Fonts,
    pub pages: Vec<Vec<Mark>>,
    /// Where the next thing goes.
    pub y: f32,
}

impl<'a> Pages<'a> {
    pub fn new(fonts: &'a Fonts) -> Self {
        Self {
            fonts,
            pages: vec![Vec::new()],
            y: TOP,
        }
    }

    pub fn draw(&mut self, mark: Mark) {
        if let Some(page) = self.pages.last_mut() {
            page.push(mark);
        }
    }

    /// Starts a new page unless this much still fits.
    pub fn need(&mut self, height: f32) {
        if self.y + height > BOTTOM {
            self.pages.push(Vec::new());
            self.y = TOP_LATER;
        }
    }

    pub fn text(&mut self, x: f32, text: &str, size: f32, weight: Weight, color: Rgb) {
        let (y, text) = (self.y, text.to_owned());
        self.draw(Mark::Text {
            x,
            y,
            size,
            weight,
            color,
            text,
        });
    }

    /// Text that ends at `right`.
    pub fn text_to(&mut self, right: f32, text: &str, size: f32, weight: Weight, color: Rgb) {
        let width = self.fonts.width(text, size, weight);
        self.text(right - width, text, size, weight, color);
    }

    pub fn rule(&mut self, y: f32, width: f32, color: Rgb) {
        let points = vec![(LEFT, y), (RIGHT, y)];
        self.draw(Mark::Line {
            points,
            width,
            color,
        });
    }

    pub fn paragraph(&mut self, text: &str, size: f32, color: Rgb) {
        for line in self.fonts.wrap(text, size, Weight::Regular, RIGHT - LEFT) {
            self.need(LINE_HEIGHT);
            self.y += LINE_HEIGHT;
            self.text(LEFT, &line, size, Weight::Regular, color);
        }
    }

    /// A heading that stays on the page of what follows it.
    pub fn heading(&mut self, title: &str, follows: f32) {
        self.need(34.0 + follows);
        self.y += 30.0;
        self.text(LEFT, title, 12.0, Weight::Bold, INK);
        self.y += 4.0;
    }

    pub fn table(&mut self, table: &Table) {
        let layout = Layout::of(self.fonts, table);
        let rows: Vec<_> = table
            .rows
            .iter()
            .map(|row| layout.lines(self.fonts, table, row))
            .collect();
        let heights = rows.iter().map(|lines| row_height(lines));
        let all = 2.0 * ROW + LINE_HEIGHT + heights.sum::<f32>();
        // A table that fits on one page is not split.
        let most = BOTTOM - TOP_LATER - 40.0;
        self.heading(table.title, if all <= most { all } else { 7.0 * ROW });
        if !table.note.is_empty() {
            self.paragraph(&table.note, TEXT, GREY);
            self.y += 3.0;
        }
        self.table_head(table, &layout);
        for (row, lines) in table.rows.iter().zip(rows) {
            let weight = weight_of(row);
            let height = row_height(&lines);
            let pages = self.pages.len();
            self.need(height);
            if self.pages.len() > pages {
                self.table_head(table, &layout);
            }
            let top = self.y;
            for ((lines, column), (left, right)) in
                lines.iter().zip(&table.columns).zip(&layout.columns)
            {
                self.y = top + ROW - 4.5;
                for line in lines {
                    match column.align {
                        Align::Left => self.text(*left, line, layout.size, weight, INK),
                        Align::Right => self.text_to(*right, line, layout.size, weight, INK),
                    }
                    self.y += LINE_HEIGHT;
                }
            }
            self.y = top + height;
            self.rule(self.y, 0.4, LINE);
        }
    }

    fn table_head(&mut self, table: &Table, layout: &Layout) {
        self.y += ROW - 3.0;
        for (column, (left, right)) in table.columns.iter().zip(&layout.columns) {
            match column.align {
                Align::Left => self.text(*left, &column.title, layout.size, Weight::Bold, GREY),
                Align::Right => {
                    self.text_to(*right, &column.title, layout.size, Weight::Bold, GREY);
                }
            }
        }
        self.y += 4.5;
        self.rule(self.y, 0.8, GREY);
    }
}

/// The size of the text and the left and right edge of each column.
struct Layout {
    size: f32,
    columns: Vec<(f32, f32)>,
}

fn weight_of(row: &Row) -> Weight {
    if row.strong {
        Weight::Bold
    } else {
        Weight::Regular
    }
}

fn row_height(lines: &[Vec<String>]) -> f32 {
    let most = lines.iter().map(Vec::len).max().unwrap_or(1);
    ROW + most.saturating_sub(1) as f32 * LINE_HEIGHT
}

impl Layout {
    /// The lines of text in each cell of a row.
    fn lines(&self, fonts: &Fonts, table: &Table, row: &Row) -> Vec<Vec<String>> {
        let cells = row.cells.iter().zip(&table.columns).zip(&self.columns);
        cells
            .map(|((cell, column), (left, right))| {
                let text = cell.to_text(table.digits);
                if column.wraps {
                    fonts.wrap(&text, self.size, weight_of(row), right - left)
                } else {
                    vec![text]
                }
            })
            .collect()
    }

    fn of(fonts: &Fonts, table: &Table) -> Self {
        let mut size = TEXT;
        loop {
            let widths = natural_widths(fonts, table, size);
            let gaps = GAP * widths.len().saturating_sub(1) as f32;
            let spare = RIGHT - LEFT - gaps - widths.iter().sum::<f32>();
            // A table with too many columns gets smaller text.
            if spare < 0.0 && size > SMALLEST {
                size -= 0.25;
                continue;
            }
            return Self {
                size,
                columns: edges(table, widths, spare.max(0.0)),
            };
        }
    }
}

fn natural_widths(fonts: &Fonts, table: &Table, size: f32) -> Vec<f32> {
    let columns = table.columns.iter().enumerate();
    columns
        .map(|(index, column)| {
            let title = fonts.width(&column.title, size, Weight::Bold);
            if column.wraps {
                return title.max(150.0);
            }
            let cells = table.rows.iter().map(|row| {
                fonts.width(
                    &row.cells[index].to_text(table.digits),
                    size,
                    weight_of(row),
                )
            });
            cells.fold(title, f32::max)
        })
        .collect()
}

/// Text that wraps gets all the spare width. In a table of numbers it is shared
/// by the number columns, which keeps them evenly apart.
fn edges(table: &Table, widths: Vec<f32>, spare: f32) -> Vec<(f32, f32)> {
    let any_wraps = table.columns.iter().any(|column| column.wraps);
    let takes = |index: usize| {
        let column = &table.columns[index];
        if any_wraps {
            column.wraps
        } else {
            column.align == Align::Right
        }
    };
    let takers = (0..widths.len()).filter(|index| takes(*index)).count();
    let extra = spare / takers.max(1) as f32;
    let mut left = LEFT;
    let mut edges = Vec::new();
    for (index, width) in widths.into_iter().enumerate() {
        let right = left + width + if takes(index) { extra } else { 0.0 };
        edges.push((left, right));
        left = right + GAP;
    }
    edges
}
