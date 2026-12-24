//! Writes the files for made-up companies and reads them back.

use std::io::Cursor;

use calamine::{Data, Reader, Xlsx};
use jiff::{ToSpan, civil::Weekday};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use stockstar_core::{
    AccountingStandard, Currency, DateOrigin, EntityKind, Figure, FilingDate, IsinOrigin, Metric,
    rating::{Evidence, assess},
};

use super::{tables::Statement, *};

fn number(raw: &str) -> Decimal {
    raw.parse().unwrap()
}

fn figure(metric: Metric, period: &str, value: Decimal) -> StoredFigure {
    StoredFigure {
        figure: Figure {
            metric,
            period: period.parse().unwrap(),
            value,
            currency: Currency::INR,
            tag: format!("in-capmkt:{metric}"),
        },
        standard: AccountingStandard::IndAs,
        audited: Some(true),
        filed: FilingDate {
            date: "2026-05-12".parse().unwrap(),
            time: None,
            origin: DateOrigin::FileName,
        },
        isin_origin: IsinOrigin::Filing,
        version: 1,
        file_name: "INDAS_104853_1093217_12052026070812_WEB.xml".into(),
        sha256: "ab".repeat(32),
        fetched_at: "2026-12-22T10:00:00Z".parse().unwrap(),
        before: None,
    }
}

/// `scale` multiplies all amounts, to see what very large ones do.
fn report(name: &str, scale: Decimal) -> Report {
    let last: Date = "2026-12-22".parse().unwrap();
    let days = last.saturating_sub(10.years()).series(1.day());
    let prices: Vec<DailyBar> = days
        .take_while(|day| *day <= last)
        .filter(|day| !matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday))
        .enumerate()
        .map(|(index, day)| {
            let close = Decimal::from(10_000 + (index * 37) % 2_011) / Decimal::from(100) * scale;
            DailyBar {
                day,
                open: close + number("0.05"),
                high: close + number("1.15"),
                low: close - number("0.85"),
                close,
                volume: 1_234_567 * index as u64,
            }
        })
        .collect();
    let mut figures = Vec::new();
    for year in 2022..=2026_i64 {
        let period = format!("{}-04-01..{year}-03-31", year - 1);
        let quarter = format!("{year}-01-01..{year}-03-31");
        for (index, metric) in Metric::ALL.iter().enumerate() {
            let amount = Decimal::from((index as i64 + 7) * year) * number("100000.37") * scale;
            let at_end = format!("{year}-03-31");
            use stockstar_core::MetricKind::*;
            match metric.kind() {
                Flow | PerShare | AverageCount => {
                    figures.push(figure(*metric, &quarter, -amount));
                    figures.push(figure(*metric, &period, amount));
                }
                Balance | EndOfPeriod | Count => figures.push(figure(*metric, &at_end, amount)),
            }
        }
    }
    let assessment = assess(&Evidence {
        kind: EntityKind::General,
        basis: Basis::Consolidated,
        figures: &figures,
        prices: &prices[prices.len() - 1200..],
        prices_to: Some(last),
        rescaled_on: None,
        today: last.tomorrow().unwrap(),
        us: None,
        service: None,
    });
    let held = (1..=40).map(|day| HeldBar {
        day: last.saturating_sub(day.days()),
        reason: "the close of 1,017.35 is on another scale than the 508.70 on BSE, which did not jump on that day".into(),
    });
    Report {
        name: name.into(),
        symbol: "M&M-EXAMPLE".into(),
        share: "INE002A01018".parse().unwrap(),
        traded_on: "NSE and BSE".into(),
        made: last.tomorrow().unwrap(),
        basis: Some(Basis::Consolidated),
        figures,
        service: None,
        newer: None,
        quality: PriceQuality {
            source: Some(SourceKind::UpstoxApi),
            asked: Some((prices[0].day, last)),
            compared_days: 2_400,
            missing_days: 3,
            held: held.collect(),
            disputed: vec![Disputed {
                day: last,
                close: number("100"),
                other_close: number("120.5"),
            }],
        },
        // The first days are not on BSE.
        other_closes: prices[40..]
            .iter()
            .map(|bar| (bar.day, bar.close + number("0.35")))
            .collect(),
        prices,
        assessment: Some(assessment),
    }
}

/// A company from Taiwan that is listed in the United States.
fn foreign(scale: Decimal) -> Report {
    let mut report = report("Example Semiconductor Limited", scale);
    for stored in &mut report.figures {
        stored.figure.currency = "TWD".parse().unwrap();
        stored.standard = AccountingStandard::Ifrs;
        stored.file_name = "0001046179-26-000123".into();
    }
    Report {
        symbol: "EXMPL".into(),
        share: "US:EXMPL".parse().unwrap(),
        traded_on: "NYSE".into(),
        other_closes: BTreeMap::new(),
        assessment: None,
        ..report
    }
}

fn empty() -> Report {
    Report {
        basis: None,
        figures: Vec::new(),
        newer: None,
        prices: Vec::new(),
        other_closes: BTreeMap::new(),
        quality: PriceQuality::default(),
        assessment: None,
        ..report("Example Limited", Decimal::ONE)
    }
}

const LONG_NAME: &str = "The Most Excellent Example Industries, Trading and Financial Services \
     Company of the Eastern and Western Provinces (Formerly Shorter) Private and Public Limited";

#[test]
fn nothing_on_a_page_overlaps_or_leaves_the_margins() {
    let huge = number("987654.321");
    let mut few_days = report("Example Limited", Decimal::ONE);
    few_days.prices.truncate(3);
    let reports = [
        report("Example Limited", Decimal::ONE),
        report(LONG_NAME, huge),
        report(&"W".repeat(300), number("0.01")),
        few_days,
        empty(),
        foreign(Decimal::ONE),
        foreign(huge),
    ];
    for report in &reports {
        pdf::check_layout(report);
        assert!(pdf(report).unwrap().starts_with(b"%PDF-"));
    }
}

#[test]
fn the_workbook_holds_the_same_numbers() {
    let report = report("Example Limited", Decimal::ONE);
    let bytes = workbook(&report).unwrap();
    let mut book = Xlsx::new(Cursor::new(bytes)).unwrap();
    assert_eq!(
        book.sheet_names(),
        [
            "Summary",
            "Rating",
            "Results",
            "Filed values",
            "Prices",
            "Prices by year",
            "Checks"
        ]
    );
    let sheet = book.worksheet_range("Prices").unwrap();
    let rows: Vec<_> = sheet.rows().skip(4).collect();
    assert_eq!(rows.len(), report.prices.len());
    for (row, bar) in rows.iter().zip(report.prices.iter().rev()) {
        let Data::DateTime(day) = &row[0] else {
            panic!("{:?} is no day", row[0]);
        };
        let (year, month, date, ..) = day.to_ymd_hms_milli();
        assert_eq!(format!("{year}-{month:02}-{date:02}"), bar.day.to_string());
        for (cell, price) in row[1..5]
            .iter()
            .zip([bar.open, bar.high, bar.low, bar.close])
        {
            assert_eq!(*cell, Data::Float(price.to_f64().unwrap()));
        }
        assert_eq!(row[6], Data::Float(bar.volume as f64));
        let on_bse = report.other_closes.get(&bar.day);
        let on_bse = on_bse.map_or(Data::Empty, |close| Data::Float(close.to_f64().unwrap()));
        assert_eq!(row[7], on_bse);
    }

    let sheet = book.worksheet_range("Filed values").unwrap();
    let amounts: Vec<_> = sheet.rows().skip(4).map(|row| row[3].clone()).collect();
    let filed = report.figures.iter();
    let filed: Vec<_> = filed
        .map(|stored| Data::Float(stored.figure.value.to_f64().unwrap()))
        .collect();
    assert_eq!(amounts, filed);
}

/// The red line, and where results come from that are not from filings.
#[test]
fn every_rating_asks_to_check_it_and_names_a_data_service() {
    let summary = |report: &Report| {
        let mut book = Xlsx::new(Cursor::new(workbook(report).unwrap())).unwrap();
        let sheet = book.worksheet_range("Summary").unwrap();
        let cells = sheet.cells().map(|(_, _, cell)| cell.to_string());
        cells.collect::<Vec<_>>().join("\n")
    };
    let mut rated = report("Example Industries Limited", Decimal::ONE);
    assert_eq!(rated.notice(), None);
    rated.assessment.as_mut().unwrap().verdict = Verdict::Rated {
        points: number("3.7"),
        stars: 4,
        capped: false,
    };
    assert_eq!(rated.notice(), Some(DOUBLE_CHECK));
    let text = summary(&rated);
    assert!(text.contains("Double-check before you invest."), "{text}");
    assert!(!text.contains("Fincrux"), "{text}");
    rated.service = Some("Fincrux");
    rated.figures.iter_mut().for_each(|stored| {
        stored.file_name = "EXAMPLE consolidated".into();
        stored.filed.origin = DateOrigin::Fetched;
    });
    let text = summary(&rated);
    assert!(
        text.contains("Fincrux, a data service, not the official"),
        "{text}"
    );
    pdf::check_layout(&rated);
    // Without stars there is nothing to be careful with.
    assert_eq!(empty().notice(), None);
    assert!(!summary(&empty()).contains("Double-check"));
}

#[test]
fn csv_files_hold_the_exact_values() {
    let report = report("Example Limited", Decimal::ONE);
    let files = csv_files(&report).unwrap();
    let names: Vec<_> = files.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["prices", "results", "rating"]);
    let rows = |index: usize| -> Vec<csv::StringRecord> {
        csv::Reader::from_reader(files[index].1.as_slice())
            .records()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let prices = rows(0);
    assert_eq!(prices.len(), report.prices.len());
    for (row, bar) in prices.iter().zip(report.prices.iter().rev()) {
        assert_eq!(row[0], bar.day.to_string());
        assert_eq!(number(&row[4]), bar.close);
        assert_eq!(row[6], bar.volume.to_string());
        let on_bse = report.other_closes.get(&bar.day);
        assert_eq!(row[7].parse().ok(), on_bse.copied());
    }
    for (row, stored) in rows(1).iter().zip(&report.figures) {
        assert_eq!(number(&row[3]), stored.figure.value);
        assert_eq!(row[10], stored.file_name);
    }
    assert!(csv_files(&empty()).unwrap().is_empty());
}

#[test]
fn a_company_without_data_still_gives_a_workbook() {
    let bytes = workbook(&empty()).unwrap();
    let book = Xlsx::new(Cursor::new(bytes)).unwrap();
    assert_eq!(book.sheet_names(), ["Summary"]);
}

#[test]
fn amounts_carry_the_currency_of_the_company() {
    let report = foreign(Decimal::ONE);
    let years = tables::statement(&report, Statement::Years, 1).unwrap();
    assert_eq!(years.columns[0].title, "TWD million");
    let labels: Vec<_> = years.rows.iter().map(|row| row.cells[0].clone()).collect();
    assert!(labels.contains(&table::Cell::text("Diluted EPS (TWD)")));
    let prices = tables::daily_prices(&report, 1).unwrap();
    assert!(prices.note.starts_with("In USD, "), "{}", prices.note);
    assert_eq!(prices.columns.len(), 7);
    let numbers = tables::key_numbers(&report);
    let of = |label: &str| numbers.iter().find(|number| number.label == label).unwrap();
    assert_eq!(of("Last close").sign.as_deref(), Some("USD"));
    let revenue = of("Revenue");
    assert_eq!(revenue.sign.as_deref(), Some("TWD"));
    // 7 * 2026 * 100000.37, in millions.
    assert_eq!(revenue.value.to_text(report.digits()), "1,418");
    assert_eq!(revenue.note, "million, year to 31 Mar 2026");
    assert!(report.listed().ends_with("NYSE, United States"));
}
