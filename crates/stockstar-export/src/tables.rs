//! Turns a report into tables.

use std::collections::{BTreeMap, BTreeSet};

use jiff::{ToSpan, civil::Date};
use rust_decimal::Decimal;
use stockstar_core::{
    AccountingStandard, Currency, DailyBar, Digits, Figure, Market, Metric, MetricKind, Period,
    PeriodLength, StoredFigure,
    rating::{Assessment, Measure, Reading, Score, Unit, Verdict, since_last_jump},
};

use crate::{
    Report, sign,
    table::{Cell, Column, Row, Table, long_day},
};

const CRORE: Decimal = Decimal::from_parts(10_000_000, 0, 0, false, 0);
const MILLION: Decimal = Decimal::from_parts(1_000_000, 0, 0, false, 0);

/// The unit in which large amounts of a report are written.
struct Money {
    currency: Currency,
    size: Decimal,
    word: &'static str,
    /// For example "₹ crore".
    label: String,
}

impl Money {
    /// The currency that most figures have is the one of the company's books.
    fn of(report: &Report) -> Self {
        let mut counts: BTreeMap<String, (usize, Currency)> = BTreeMap::new();
        let amounts = report.figures.iter();
        for stored in amounts.filter(|stored| !stored.figure.metric.kind().is_count()) {
            let currency = stored.figure.currency;
            counts
                .entry(currency.to_string())
                .or_insert((0, currency))
                .0 += 1;
        }
        let most = counts.into_values().max_by_key(|(count, _)| *count);
        let currency = most.map_or(report.market().currency(), |(_, currency)| currency);
        let (size, word) = match report.market() {
            Market::India => (CRORE, "crore"),
            Market::UnitedStates => (MILLION, "million"),
        };
        Self {
            currency,
            size,
            word,
            label: format!("{} {word}", sign(currency)),
        }
    }
}

/// A number worth knowing first.
pub struct KeyNumber {
    pub label: String,
    pub value: Cell,
    /// The currency of the value, if it is money.
    pub sign: Option<String>,
    pub note: String,
}

pub fn key_numbers(report: &Report) -> Vec<KeyNumber> {
    let mut numbers = Vec::new();
    let mut add = |label: &str, value: Cell, sign: Option<String>, note: String| {
        let label = label.to_owned();
        numbers.push(KeyNumber {
            label,
            value,
            sign,
            note,
        });
    };
    let price = || Some(sign(report.market().currency()));
    let (bars, _) = since_last_jump(&report.prices, report.market());
    if let Some(last) = bars.last() {
        add(
            "Last close",
            Cell::Number(last.close, 2),
            price(),
            long_day(last.day),
        );
        let year = year_before(bars, last.day);
        let change = year.and_then(|year| percent_change(year.close, last.close));
        if let (Some(year), Some(change)) = (year, change) {
            let since = format!("since {}", long_day(year.day));
            add("Change in one year", Cell::Percent(change), None, since);
        }
        let start = last.day.saturating_sub(1.year());
        let recent = || bars.iter().filter(|bar| bar.day > start);
        if let Some(bar) = recent().max_by_key(|bar| bar.high) {
            add(
                "Highest in one year",
                Cell::Number(bar.high, 2),
                price(),
                long_day(bar.day),
            );
        }
        if let Some(bar) = recent().min_by_key(|bar| bar.low) {
            add(
                "Lowest in one year",
                Cell::Number(bar.low, 2),
                price(),
                long_day(bar.day),
            );
        }
    }
    let Some(assessment) = &report.assessment else {
        for (label, value, sign, note) in latest_year(report) {
            add(label, value, Some(sign), note);
        }
        return numbers;
    };
    if let Some(value) = assessment.market_value {
        let money = Money::of(report);
        add(
            "Market value",
            Cell::Number(value / money.size, 0),
            price(),
            format!("{}, all shares", money.word),
        );
    }
    let year = assessment
        .year
        .map(|year| format!("year to {}", long_day(year.end())));
    let scores = || assessment.factors.iter().flat_map(|factor| &factor.scores);
    for (measure, label) in [
        (Measure::PriceToEarnings, "Price to earnings"),
        (Measure::PriceToBook, "Price to book value"),
        (Measure::ReturnOnEquity, "Return on equity"),
    ] {
        if let Some(score) = scores().find(|score| score.measure == measure) {
            let value = reading(score);
            if value != Cell::Empty {
                add(label, value, None, year.clone().unwrap_or_default());
            }
        }
    }
    numbers
}

/// The results of the latest year, for a company without a rating.
fn latest_year(report: &Report) -> Vec<(&'static str, Cell, String, String)> {
    let money = Money::of(report);
    let figures = || report.figures.iter().map(|stored| &stored.figure);
    let of_a_year = figures().filter(|figure| figure.period.length() == Some(PeriodLength::Year));
    let Some(year) = of_a_year
        .map(|figure| figure.period)
        .max_by_key(Period::end)
    else {
        return Vec::new();
    };
    let find = |metrics: &[Metric]| {
        let of = |metric: &Metric| {
            figures().find(|figure| {
                (figure.metric, figure.period, figure.currency) == (*metric, year, money.currency)
            })
        };
        metrics.iter().find_map(of)
    };
    let end = long_day(year.end());
    let word = money.word;
    let mut found = Vec::new();
    for (label, metrics) in [
        ("Revenue", &[Metric::Revenue, Metric::InterestEarned][..]),
        ("Net profit", &[Metric::NetProfitOwners, Metric::NetProfit]),
        ("Diluted EPS", &[Metric::DilutedEps]),
    ] {
        let Some(figure) = find(metrics) else {
            continue;
        };
        let (value, note) = if is_per_share(figure.metric) {
            (Cell::Number(figure.value, 2), format!("year to {end}"))
        } else {
            let value = Cell::Number(figure.value / money.size, 0);
            (value, format!("{word}, year to {end}"))
        };
        found.push((label, value, sign(money.currency), note));
    }
    found
}

/// The close one year before a day, or the last one before that.
fn year_before(bars: &[DailyBar], day: Date) -> Option<&DailyBar> {
    let wanted = day.saturating_sub(1.year());
    let bar = bars.iter().rev().find(|bar| bar.day <= wanted)?;
    (bar.day.saturating_add(14.days()) >= wanted).then_some(bar)
}

fn percent_change(before: Decimal, now: Decimal) -> Option<Decimal> {
    let ratio = now.checked_div(before)? - Decimal::ONE;
    ratio.checked_mul(Decimal::ONE_HUNDRED)
}

/// How many measures count, if that is not all of them.
pub fn measures(assessment: &Assessment) -> Option<String> {
    let (used, all) = assessment.measures();
    (used < all).then(|| format!("{used} of {all} measures"))
}

pub fn reading(score: &Score) -> Cell {
    match (score.reading, score.measure.unit()) {
        (Reading::Settled { .. }, _) => Cell::Empty,
        (Reading::Value(value), Unit::Percent) => Cell::Percent(value),
        (Reading::Value(value), Unit::Times) => Cell::Times(value),
        (Reading::Value(value), Unit::Years) => {
            Cell::Text(format!("{} of {}", value.normalize(), score.figures.len()))
        }
    }
}

/// Every measure behind the stars, with its points.
pub fn rating(assessment: &Assessment) -> Table {
    let mut rows = Vec::new();
    for factor in &assessment.factors {
        rows.push(Row {
            cells: vec![
                Cell::text(factor.factor.label()),
                Cell::Empty,
                factor
                    .points
                    .map_or(Cell::Empty, |points| Cell::Number(points, 2)),
                Cell::text(format!("{}%", factor.factor.weight())),
                Cell::Empty,
            ],
            strong: true,
        });
        for score in &factor.scores {
            let remark = match score.reading {
                Reading::Settled { because, .. } => because,
                Reading::Value(_) => "",
            };
            rows.push(Row::from(vec![
                Cell::text(score.measure.label()),
                reading(score),
                Cell::Count(u64::from(score.points)),
                Cell::Empty,
                Cell::text(remark),
            ]));
        }
        let left_out = assessment.left_out.iter();
        for left in left_out.filter(|left| left.factor == factor.factor) {
            rows.push(Row::from(vec![
                Cell::text(left.measure.label()),
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                Cell::Text(format!("Left out. {}", left.because)),
            ]));
        }
    }
    let mut columns = vec![
        Column::left("Measure"),
        Column::right("Value"),
        Column::right("Points (1 to 5)"),
        Column::right("Weight"),
        Column::long("Remark"),
    ];
    let no_remark = |row: &Row| row.cells[4].to_text(Digits::Indian).is_empty();
    if rows.iter().all(no_remark) {
        columns.pop();
        rows.iter_mut().for_each(|row| row.cells.truncate(4));
    }
    Table {
        title: "How the rating came about",
        digits: Digits::Indian,
        note: measures(assessment).map_or(String::new(), |measures| {
            format!(
                "The stars come from {measures}. The filings do not state what the others need."
            )
        }),
        columns,
        rows,
    }
}

/// The verdict in one line.
pub fn verdict(assessment: &Assessment) -> String {
    match &assessment.verdict {
        Verdict::Rated { points, capped, .. } => {
            let cap = if *capped {
                ", capped because the latest year ended with a loss"
            } else {
                ""
            };
            format!(
                "{} of 5{cap}",
                Cell::Number(*points, 2).to_text(Digits::Indian)
            )
        }
        Verdict::NotRated { .. } => "No rating".to_owned(),
    }
}

/// Which figures stand side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Statement {
    Years,
    Quarters,
    BalanceSheet,
}

impl Statement {
    fn title(self) -> &'static str {
        match self {
            Self::Years => "Results by year",
            Self::Quarters => "Results by quarter",
            Self::BalanceSheet => "Balance sheet",
        }
    }

    fn note(self) -> &'static str {
        match self {
            Self::Years => "Years that end on the day shown, the latest first.",
            Self::Quarters => "Quarters that end on the day shown, the latest first.",
            Self::BalanceSheet => "At the end of the day shown, the latest first.",
        }
    }

    fn has_column_for(self, figure: &Figure) -> bool {
        match self {
            Self::Years => figure.period.length() == Some(PeriodLength::Year),
            Self::Quarters => figure.period.length() == Some(PeriodLength::Quarter),
            Self::BalanceSheet => figure.metric.kind() == MetricKind::Balance,
        }
    }

    fn has_row_for(self, metric: Metric) -> bool {
        match metric.kind() {
            MetricKind::Flow | MetricKind::PerShare | MetricKind::AverageCount => {
                self != Self::BalanceSheet
            }
            MetricKind::Balance | MetricKind::Count => self == Self::BalanceSheet,
            // The number of shares and bad loans are stated every quarter.
            MetricKind::EndOfPeriod => self != Self::Years,
        }
    }
}

/// The figures of the latest years, quarters or balance sheets side by side.
pub fn statement(report: &Report, which: Statement, most: usize) -> Option<Table> {
    let figures = || report.figures.iter().map(|stored| &stored.figure);
    let columns = figures().filter(|figure| which.has_column_for(figure));
    let periods: BTreeSet<Period> = columns.map(|figure| figure.period).collect();
    let mut periods: Vec<Period> = periods.into_iter().collect();
    periods.sort_by_key(|period| std::cmp::Reverse(period.end()));
    periods.truncate(most);
    if periods.is_empty() {
        return None;
    }
    let money = Money::of(report);
    let value = |metric: Metric, period: &Period| {
        let at_end = Period::Instant(period.end());
        let found = figures().find(|figure| {
            figure.metric == metric && (figure.period == *period || figure.period == at_end)
        });
        match found {
            None => Cell::Empty,
            Some(figure) if metric.kind().is_count() => Cell::Number(figure.value / money.size, 2),
            Some(figure) if figure.currency != money.currency => {
                Cell::text(format!("{} {}", figure.currency, figure.value))
            }
            Some(figure) if is_per_share(metric) => Cell::Number(figure.value, 2),
            Some(figure) => Cell::Number(figure.value / money.size, 2),
        }
    };
    let metrics = Metric::ALL.iter().copied();
    let rows = metrics
        .filter(|metric| which.has_row_for(*metric))
        .filter_map(|metric| {
            let values: Vec<Cell> = periods.iter().map(|period| value(metric, period)).collect();
            if values.iter().all(|value| *value == Cell::Empty) {
                return None;
            }
            let mut label = metric.label().to_owned();
            if is_per_share(metric) {
                label += &format!(" ({})", sign(money.currency));
            } else if metric.kind().is_count() {
                label += &format!(" ({})", money.word);
            }
            let mut cells = vec![Cell::Text(label)];
            cells.extend(values);
            Some(Row {
                cells,
                strong: matches!(
                    metric,
                    Metric::Revenue
                        | Metric::InterestEarned
                        | Metric::NetProfit
                        | Metric::TotalAssets
                        | Metric::TotalEquity
                ),
            })
        });
    let mut columns = vec![Column::left(money.label.clone())];
    columns.extend(
        periods
            .iter()
            .map(|period| Column::right(long_day(period.end()))),
    );
    let basis = report
        .basis
        .map_or(String::new(), |basis| format!("{basis} figures. "));
    let mut note = basis + which.note();
    if report.market() == Market::UnitedStates && which != Statement::BalanceSheet {
        note += " Amounts per share are as filed: after a split, only the years in later filings \
                 are on the new scale.";
    }
    let is_foreign = |stored: &StoredFigure| stored.standard == AccountingStandard::Ifrs;
    if report.market() == Market::UnitedStates && report.figures.iter().any(is_foreign) {
        note += " One share on an exchange in the United States can stand for several shares of \
                 the company.";
    }
    if let Some(newer) = &report.newer {
        note += &format!(" Note: {newer}.");
    }
    Some(Table {
        title: which.title(),
        digits: report.digits(),
        note,
        columns,
        rows: rows.collect(),
    })
}

fn is_per_share(metric: Metric) -> bool {
    metric.kind() == MetricKind::PerShare || metric == Metric::FaceValue
}

/// One line for each calendar year, the latest first.
pub fn price_years(report: &Report) -> Option<Table> {
    let bars = &report.prices;
    let first_day = bars.first()?.day;
    let mut rows = Vec::new();
    let mut before: Option<Decimal> = None;
    for year in bars.chunk_by(|a, b| a.day.year() == b.day.year()) {
        let (first, last) = (year.first()?, year.last()?);
        let change = before.and_then(|before| percent_change(before, last.close));
        let volume = year
            .iter()
            .fold(0_u64, |sum, bar| sum.saturating_add(bar.volume));
        rows.push(Row::from(vec![
            Cell::text(first.day.year().to_string()),
            Cell::Number(first.open, 2),
            Cell::Number(year.iter().map(|bar| bar.high).max()?, 2),
            Cell::Number(year.iter().map(|bar| bar.low).min()?, 2),
            Cell::Number(last.close, 2),
            change.map_or(Cell::Empty, Cell::Percent),
            Cell::Count(year.len() as u64),
            Cell::Count(volume),
        ]));
        before = Some(last.close);
    }
    rows.reverse();
    let last_day = bars.last()?.day;
    Some(Table {
        title: "Prices by year",
        digits: report.digits(),
        note: format!(
            "In {}, from {} to {}. The change is from the last close of the year before.",
            sign(report.market().currency()),
            long_day(first_day),
            long_day(last_day)
        ),
        columns: vec![
            Column::left("Year"),
            Column::right("Open"),
            Column::right("High"),
            Column::right("Low"),
            Column::right("Close"),
            Column::right("Change"),
            Column::right("Days"),
            Column::right("Volume"),
        ],
        rows,
    })
}

/// One line for each trading day, the latest first.
pub fn daily_prices(report: &Report, most: usize) -> Option<Table> {
    let bars = &report.prices;
    let last = bars.last()?;
    let has_other = !report.other_closes.is_empty();
    let start = bars.len().saturating_sub(most);
    let rows = (start..bars.len()).rev().map(|index| {
        let bar = &bars[index];
        let before = index.checked_sub(1).map(|index| bars[index].close);
        let change = before.and_then(|before| percent_change(before, bar.close));
        let mut cells = vec![
            Cell::Day(bar.day),
            Cell::Number(bar.open, 2),
            Cell::Number(bar.high, 2),
            Cell::Number(bar.low, 2),
            Cell::Number(bar.close, 2),
            change.map_or(Cell::Empty, Cell::Percent),
            Cell::Count(bar.volume),
        ];
        if has_other {
            let there = report.other_closes.get(&bar.day);
            cells.push(there.map_or(Cell::Empty, |close| Cell::Number(*close, 2)));
        }
        Row::from(cells)
    });
    let mut columns = vec![
        Column::left("Day"),
        Column::right("Open"),
        Column::right("High"),
        Column::right("Low"),
        Column::right("Close"),
        Column::right("Change"),
        Column::right("Volume"),
    ];
    if has_other {
        let [_, there] = report.places();
        columns.push(Column::right(format!("Close on {there}")));
    }
    Some(Table {
        title: "Daily prices",
        digits: report.digits(),
        note: format!(
            "In {}, the last {} trading days to {}.",
            sign(report.market().currency()),
            bars.len() - start,
            long_day(last.day)
        ),
        columns,
        rows: rows.collect(),
    })
}

pub fn checks(assessment: &Assessment) -> Table {
    let row = |check: &stockstar_core::rating::Check| Row {
        cells: vec![
            Cell::text(check.kind.label()),
            Cell::text(check.state.label()),
            Cell::text(check.detail.clone()),
        ],
        strong: false,
    };
    Table {
        title: "Checks of the results",
        digits: Digits::Indian,
        note: String::new(),
        columns: vec![
            Column::left("Check"),
            Column::left("Result"),
            Column::long("Detail"),
        ],
        rows: assessment.checks.iter().map(row).collect(),
    }
}

/// How complete the prices are and what they were checked against.
pub fn price_checks(report: &Report) -> Option<Table> {
    let quality = &report.quality;
    let (first, last) = quality.asked?;
    let (_, jump) = since_last_jump(&report.prices, report.market());
    let count = |count: usize| Cell::Count(count as u64);
    let row = |label: &str, value: Cell, detail: String| {
        Row::from(vec![Cell::text(label), value, Cell::Text(detail)])
    };
    let mut rows = vec![
        row(
            "Days with prices",
            count(report.prices.len()),
            format!("asked for from {} to {}", long_day(first), long_day(last)),
        ),
        row(
            "Days held back",
            count(quality.held.len()),
            "as their prices cannot be right; they are left out everywhere".into(),
        ),
    ];
    let compared = Cell::Count(u64::from(quality.compared_days));
    match report.market() {
        Market::UnitedStates if quality.compared_days == 0 => rows.push(row(
            "Days compared",
            compared,
            "as no second source has given its prices".into(),
        )),
        Market::UnitedStates => rows.extend([
            row(
                "Days compared",
                compared,
                "that also have a price on DoltHub".into(),
            ),
            row(
                "Days far apart",
                count(quality.disputed.len()),
                "by more than 1%, with no sign of which one is right; they are kept".into(),
            ),
        ]),
        Market::India => {
            rows.push(row(
                "Days compared",
                compared,
                match quality.compared_days {
                    0 => "as the share has no prices on a second exchange".into(),
                    _ => "that also have a price on BSE".into(),
                },
            ));
            if quality.compared_days > 0 {
                rows.push(row(
                    "Days far apart",
                    count(quality.disputed.len()),
                    "from the price on BSE, with no sign of which one is right; they are kept"
                        .into(),
                ));
            }
            rows.push(row(
                "Days without a price",
                Cell::Count(u64::from(quality.missing_days)),
                "on which the exchange was open, usually as nobody traded this share".into(),
            ));
        }
    }
    if let Some(day) = jump {
        rows.push(row(
            "Sudden jump",
            Cell::Day(day),
            match report.market() {
                Market::India => {
                    "that trading cannot explain, as in a demerger; earlier prices are on another scale"
                }
                Market::UnitedStates => {
                    "from one day to the next, by real news or by a split that is not listed"
                }
            }
            .into(),
        ));
    }
    Some(Table {
        title: "Checks of the prices",
        digits: report.digits(),
        note: String::new(),
        columns: vec![
            Column::left("Check"),
            Column::right("Result"),
            Column::long("Detail"),
        ],
        rows,
    })
}

/// The days that were held back or are far from the price of the second source.
pub fn doubtful_days(report: &Report) -> Option<Table> {
    let [first, second] = report.places();
    let held = report
        .quality
        .held
        .iter()
        .map(|held| (held.day, "held back", held.reason.clone()));
    let disputed = report.quality.disputed.iter().map(|day| {
        let here = Cell::Number(day.close, 2).to_text(report.digits());
        let there = Cell::Number(day.other_close, 2).to_text(report.digits());
        (
            day.day,
            "kept",
            format!("the close is {here} on {first} and {there} on {second}"),
        )
    });
    let mut days: Vec<_> = held.chain(disputed).collect();
    if days.is_empty() {
        return None;
    }
    days.sort_by_key(|(day, ..)| std::cmp::Reverse(*day));
    let rows = days.into_iter().map(|(day, state, detail)| {
        Row::from(vec![Cell::Day(day), Cell::text(state), Cell::Text(detail)])
    });
    Some(Table {
        title: "Days in doubt",
        digits: report.digits(),
        note: String::new(),
        columns: vec![
            Column::left("Day"),
            Column::left("Price"),
            Column::long("Reason"),
        ],
        rows: rows.collect(),
    })
}

/// Every stored figure with everything needed to find it in its file.
pub fn filed_values(report: &Report) -> Option<Table> {
    let figures = &report.figures;
    if figures.is_empty() {
        return None;
    }
    let row = |stored: &StoredFigure| {
        let figure = &stored.figure;
        Row::from(vec![
            Cell::text(figure.metric.label()),
            figure.period.start().map_or(Cell::Empty, Cell::Day),
            Cell::Day(figure.period.end()),
            Cell::Number(figure.value, 2),
            Cell::text(match figure.metric.kind().is_count() {
                true => "shares",
                false => figure.currency.as_str(),
            }),
            Cell::text(stored.standard.label()),
            Cell::text(match stored.audited {
                Some(true) => "yes",
                Some(false) => "no",
                None => "not stated",
            }),
            Cell::Day(stored.filed.date),
            Cell::Count(u64::from(stored.version)),
            Cell::text(figure.tag.clone()),
            Cell::text(stored.file_name.clone()),
            Cell::text(stored.sha256.clone()),
        ])
    };
    Some(Table {
        title: "Filed values",
        digits: report.digits(),
        note: match report.service {
            Some(name) => format!(
                "In full units, as {name} gave them. It is a data service; these are not the official filings."
            ),
            None => "The exact amounts from the filings, in full units.".into(),
        },
        columns: vec![
            Column::left("Figure"),
            Column::left("From"),
            Column::left("To"),
            Column::right("Amount"),
            Column::left("Unit"),
            Column::left("Standard"),
            Column::left("Audited"),
            Column::left(known_since(report)),
            Column::right("Version"),
            Column::left("Tag"),
            Column::left("File"),
            Column::left("SHA-256"),
        ],
        rows: figures.iter().map(row).collect(),
    })
}

/// The title of the day on which a figure came out.
fn known_since(report: &Report) -> &'static str {
    match report.service {
        Some(_) => "Fetched on",
        None => "Filed on",
    }
}

/// The files behind the figures, the latest first.
pub fn sources(report: &Report) -> Option<Table> {
    let files: BTreeSet<_> = report
        .figures
        .iter()
        .map(|stored| {
            (
                std::cmp::Reverse(stored.filed.date),
                stored.file_name.as_str(),
                stored.version,
                stored.standard.label(),
            )
        })
        .collect();
    if files.is_empty() {
        return None;
    }
    let rows = files.into_iter().map(|(filed, file, version, standard)| {
        Row::from(vec![
            Cell::Day(filed.0),
            Cell::text(standard),
            Cell::Count(u64::from(version)),
            Cell::text(file),
        ])
    });
    Some(Table {
        title: "Files behind the results",
        digits: report.digits(),
        note: String::new(),
        columns: vec![
            Column::left(known_since(report)),
            Column::left("Standard"),
            Column::right("Version"),
            Column::long("File"),
        ],
        rows: rows.collect(),
    })
}
