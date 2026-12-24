//! The chart, with keys and with the mouse.

use jiff::{ToSpan, civil::Weekday};
use rust_decimal::Decimal;
use stockstar_core::{PriceFetch, SourceKind};
use stockstar_store::PriceUpdate;

use super::*;

const LEFT: MouseButton = MouseButton::Left;
const RIGHT: MouseButton = MouseButton::Right;
const USUAL: (u16, u16) = (130, 40);

/// The price goes up and down on every weekday from 2024 to 22 December 2026,
/// and has another volume each day.
fn waves() -> Vec<DailyBar> {
    let first = Date::constant(2024, 1, 1);
    let last = Date::constant(2026, 12, 22);
    let days = first.series(1.day()).take_while(|day| *day <= last);
    let open = days.filter(|day| !matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday));
    let bars = open.zip(0i64..).map(|(day, index)| {
        let close = |index: i64| 20_000 + index * 9 + (index * 131) % 900;
        let (before, now) = (close((index - 1).max(0)), close(index));
        DailyBar {
            day,
            open: Decimal::new(before + 20, 2),
            high: Decimal::new(before.max(now) + 150, 2),
            low: Decimal::new(before.min(now) - 130, 2),
            close: Decimal::new(now, 2),
            volume: 10_000 + (index as u64 * 977) % 5_000,
        }
    });
    bars.collect()
}

fn charted() -> Desk {
    let mut store = store_with_results(460);
    let bars = waves();
    let (first, last) = (bars[0].day, bars[bars.len() - 1].day);
    let update = PriceUpdate {
        asked_from: first,
        asked_to: last,
        wanted_from: None,
        fetches: vec![PriceFetch {
            source: SourceKind::UpstoxApi,
            first_day: first,
            last_day: last,
            sha256: String::new(),
            byte_len: 0,
            fetched_at: now(),
            bars,
            held: Vec::new(),
        }],
        replace: false,
        rescaled_on: Some(Date::constant(2026, 6, 10)),
        other_closes: Default::default(),
        disputed: Vec::new(),
    };
    let share: ShareId = "INE0SYNTH010".parse().unwrap();
    store.save_prices(&share, &update).unwrap();
    let mut desk = Desk::new(store);
    desk.press("3").screen();
    desk
}

impl Desk {
    /// The place of the chart in a window of this size.
    fn chart(&mut self, (width, height): (u16, u16)) -> Rect {
        self.size(width, height);
        let mut places = (0..height).flat_map(|row| (0..width).map(move |column| (column, row)));
        places
            .find_map(|(column, row)| {
                let (area, spot) = self.app.spots.at(column, row)?;
                (spot == Spot::Chart).then_some(area)
            })
            .unwrap()
    }

    fn drag(&mut self, button: MouseButton, from: u16, to: u16, row: u16) -> &mut Self {
        self.mouse(MouseEventKind::Down(button), (from, row));
        for column in [from.midpoint(to), to] {
            self.mouse(MouseEventKind::Drag(button), (column, row));
        }
        self.mouse(MouseEventKind::Up(button), (to, row))
    }

    fn cursor(&self) -> Option<String> {
        self.app.charts.cursor.map(|day| day.to_string())
    }

    /// The line below the tools, which starts with the day.
    fn values(&mut self) -> String {
        self.line("  open ").trim_matches([' ', '│']).to_owned()
    }
}

#[test]
fn the_chart_names_the_exact_stored_values() {
    let mut desk = charted();
    let bars = waves();
    let last = &bars[bars.len() - 1];
    desk.press("[[").screen();
    let screen = desk.screen();
    let close = format!("EXAMPLEIND  ₹{}  22 Dec 2026", last.close);
    has(&screen, &[&close, "one candle a day", "4,600"]);
    let value = |price: Decimal| crate::format::price(price, Market::India);
    for back in 0..3 {
        desk.key(KeyCode::Left);
        let bar = &bars[bars.len() - 1 - back];
        let volume = Market::India.digits().group(bar.volume.into(), 0);
        let wanted = [
            bar.day.strftime("%d %b %Y").to_string(),
            format!("open {}", value(bar.open)),
            format!("high {}", value(bar.high)),
            format!("low {}", value(bar.low)),
            format!("close {}", value(bar.close)),
            format!("volume {volume}"),
        ];
        let wanted: Vec<&str> = wanted.iter().map(String::as_str).collect();
        has(&desk.values(), &wanted);
    }
    // The average of the last 200 closes up to that day.
    let day = bars.len() - 3;
    let sum: Decimal = bars[day - 199..=day].iter().map(|bar| bar.close).sum();
    let average = format!("200-day average {}", value(sum / Decimal::from(200)));
    has(&desk.screen(), &[&average]);
    desk.key(KeyCode::Right);
    has(&desk.values(), &["21 Dec 2026"]);
    // The first key takes the cross-hair away, and the second one leaves.
    desk.key(KeyCode::Esc);
    assert_eq!((desk.app.screen, desk.cursor()), (Screen::Charts, None));
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.screen, Screen::Watchlist);
}

#[test]
fn ranges_are_chosen_by_key_and_by_click() {
    let mut desk = charted();
    let first = |desk: &mut Desk| {
        desk.screen();
        desk.key(KeyCode::Home);
        let day = desk.cursor().unwrap();
        desk.key(KeyCode::Esc);
        day
    };
    // One month and three, day by day.
    desk.click("1M ");
    assert_eq!(first(&mut desk), "2026-11-23");
    desk.click("3M ");
    assert_eq!(first(&mut desk), "2026-09-23");
    has(&desk.screen(), &["one candle a day"]);
    // More than there is room for, which is said, and nothing is left out.
    desk.click("All ");
    let text = "one candle a month, as there is no room for 777 days";
    has(&desk.screen(), &[text]);
    desk.key(KeyCode::Home);
    has(&desk.values(), &["01 Jan to 31 Jan 2024", "open 200.20"]);
    desk.key(KeyCode::Esc).press("y");
    has(&desk.screen(), &["one candle a week, as there is no"]);
    // A line has room for every day.
    desk.press("0c");
    has(&desk.screen(), &["one point a day"]);
    desk.key(KeyCode::Home).screen();
    assert_eq!(desk.cursor().unwrap(), "2024-01-01");
    // The user can always have longer candles, and then days again.
    desk.key(KeyCode::Esc).press("c[[[m");
    has(&desk.screen(), &["one candle a month "]);
    desk.click("w week");
    has(&desk.screen(), &["one candle a week "]);
    desk.press("t").click("d day");
    let screen = desk.screen();
    has(&screen, &["one candle a day "]);
}

#[test]
fn the_wheel_zooms_at_the_mouse() {
    for window in WINDOWS {
        let mut desk = charted();
        let chart = desk.chart(window);
        for part in [0, 1, 2, 3, 4] {
            desk.press("[[");
            desk.press("]]");
            desk.size(window.0, window.1);
            let column = chart.x + (chart.width - 1) * part / 4;
            let at = |desk: &mut Desk| {
                let row = chart.y + 2;
                desk.size(window.0, window.1);
                desk.mouse(MouseEventKind::Down(LEFT), (column, row))
                    .mouse(MouseEventKind::Up(LEFT), (column, row));
                desk.app.charts.cursor.take().unwrap()
            };
            let before = at(&mut desk);
            for _ in 0..4 {
                desk.mouse(MouseEventKind::ScrollUp, (column, chart.y + 2));
                desk.size(window.0, window.1);
            }
            // As exact as a candle, which can be a week or a month.
            let after = at(&mut desk);
            let away = (after - before).get_days().abs();
            assert!(away <= 31, "{window:?} {part}: {before} {after}");
        }
        // As far as it goes, in and out.
        for _ in 0..40 {
            desk.mouse(MouseEventKind::ScrollUp, (chart.x + 5, chart.y + 2));
            desk.size(window.0, window.1);
        }
        assert!(desk.size(window.0, window.1).contains("a day"));
        for _ in 0..60 {
            desk.mouse(MouseEventKind::ScrollDown, (chart.x + 5, chart.y + 2));
            desk.size(window.0, window.1);
        }
        desk.key(KeyCode::Home);
        assert!(desk.cursor().unwrap().as_str() < "2024-04");
    }
}

#[test]
fn dragging_moves_through_time_and_a_click_points() {
    let mut desk = charted();
    desk.press("[[");
    let chart = desk.chart(USUAL);
    let row = chart.y + 3;
    let middle = chart.x + chart.width / 2;
    // To the right is back in time. The cross-hair does not come with it.
    desk.drag(LEFT, chart.x + 10, chart.right() - 10, row);
    assert_eq!(desk.cursor(), None);
    desk.screen();
    desk.key(KeyCode::Home);
    let start = desk.cursor().unwrap();
    assert!(start.as_str() < "2026-08-01", "{start}");
    // And the same way back.
    desk.key(KeyCode::Esc).screen();
    desk.drag(LEFT, chart.right() - 10, chart.x + 10, row)
        .screen();
    desk.key(KeyCode::Home);
    assert_eq!(desk.cursor().unwrap(), "2026-09-23");
    // It ends at the first and at the last day.
    desk.key(KeyCode::Esc);
    for _ in 0..40 {
        desk.drag(LEFT, chart.x, chart.right() - 1, row).screen();
    }
    desk.key(KeyCode::Home);
    assert_eq!(desk.cursor().unwrap(), "2024-01-01");
    desk.key(KeyCode::End).screen();
    has(&desk.values(), &["22 Dec 2026"]);

    // The cross-hair stands where the click was.
    desk.mouse(MouseEventKind::Down(LEFT), (middle, row));
    desk.mouse(MouseEventKind::Up(LEFT), (middle, row));
    let screen = desk.screen();
    let line = screen.lines().nth(usize::from(chart.bottom()) - 1).unwrap();
    let column = line
        .chars()
        .skip(usize::from(chart.x))
        .position(|c| c == '│');
    let column = chart.x + u16::try_from(column.unwrap()).unwrap();
    assert!(column.abs_diff(middle) <= 1, "{column} {middle}\n{screen}");
    // Other places do nothing.
    let cursor = desk.cursor();
    desk.drag(RIGHT, 5, 60, 1)
        .drag(LEFT, 60, 80, chart.bottom() + 1);
    assert_eq!(desk.cursor(), cursor);
}

#[test]
fn the_right_button_measures_between_two_days() {
    let mut desk = charted();
    let bars = waves();
    desk.press("[[");
    let chart = desk.chart(USUAL);
    let measured = |desk: &mut Desk| desk.line(" by the calendar");
    // From the last day back to the first one, and it reads in order of time.
    desk.drag(RIGHT, chart.right() - 1, chart.x, chart.y + 2);
    let first = bars
        .iter()
        .position(|bar| bar.day == Date::constant(2026, 9, 23));
    let (first, last) = (&bars[first.unwrap()], &bars[bars.len() - 1]);
    let gap = last.close - first.close;
    let percent = gap / first.close * Decimal::ONE_HUNDRED;
    let wanted = format!(
        "23 Sep 2026 → 22 Dec 2026  +₹{gap}  +{:.1}%",
        percent.round_dp(1)
    );
    let line = measured(&mut desk);
    has(&line, &[&wanted, "64 trading days, 90 by the calendar"]);
    // A click ends it.
    desk.mouse(MouseEventKind::Down(LEFT), (chart.x + 9, chart.y + 2));
    assert!(!desk.screen().contains("by the calendar"));

    // The same with keys.
    desk.key(KeyCode::End).press("x");
    for _ in 0..5 {
        desk.key(KeyCode::Left).screen();
    }
    has(
        &measured(&mut desk),
        &["15 Dec 2026 → 22 Dec 2026", "5 trading days, 7 by"],
    );
    desk.press("x");
    assert!(!desk.screen().contains("by the calendar"));
}

#[test]
fn studies_are_switched_on_and_off() {
    let mut desk = charted();
    let screen = desk.screen();
    has(
        &screen,
        &[
            "200-day average",
            "Volume",
            "Fall",
            "from the highest close",
        ],
    );
    assert!(!screen.contains("20-day average") && !screen.contains("RSI 14"));
    desk.press("a").click("i RSI");
    has(
        &desk.screen(),
        &["20-day average", "50-day average", "RSI 14", "70"],
    );
    desk.press("a").click("f fall");
    let screen = desk.screen();
    assert!(!screen.contains("-day average") && !screen.contains("from the highest"));
    // Marks for the split and for results. What the cross-hair stands on is
    // explained.
    let plot = desk.chart(USUAL);
    let mut rows = screen.lines().skip(usize::from(plot.y));
    let row = rows.find(|line| line.contains('S') && !line.contains("RSI"));
    let row = row.unwrap_or_else(|| panic!("no mark in\n{screen}"));
    let column = row.chars().position(|letter| letter == 'S').unwrap();
    let place = (u16::try_from(column).unwrap(), plot.y + 1);
    desk.mouse(MouseEventKind::Down(LEFT), place);
    has(
        &desk.screen(),
        &["S a new scale since then, as after a split or bonus"],
    );
    // Even percentage steps move the lines, and not the values.
    let before = desk.values();
    desk.press("g");
    assert_eq!(desk.values(), before);
}

#[test]
fn what_was_asked_for_last_has_room_in_a_small_window() {
    let mut desk = charted();
    for window in [(80, 24), (64, 18)] {
        desk.chart(window);
        let is_drawn = |desk: &mut Desk| {
            let screen = desk.size(window.0, window.1);
            (screen.contains("RSI 14"), screen.contains("Fall "))
        };
        if !is_drawn(&mut desk).1 {
            desk.press("f");
        }
        assert_eq!(is_drawn(&mut desk), (false, true), "{window:?}");
        desk.press("i");
        assert_eq!(is_drawn(&mut desk), (true, false), "{window:?}");
        desk.press("f");
        assert_eq!(is_drawn(&mut desk), (false, true), "{window:?}");
        desk.press("f");
        assert!(!is_drawn(&mut desk).1, "{window:?}");
        // Back to how it began.
        if is_drawn(&mut desk).0 {
            desk.press("i");
        }
    }
}

#[test]
fn the_price_of_today_is_drawn_apart() {
    let mut desk = charted();
    desk.press("[[").screen();
    let bar = DailyBar {
        day: Date::constant(2026, 12, 23),
        open: Decimal::from(270),
        high: Decimal::from(275),
        low: Decimal::from(268),
        close: Decimal::from(271),
        volume: 5,
    };
    let today = Today {
        share: "INE0SYNTH010".parse().unwrap(),
        bar: Some(bar),
        at: "2026-12-23T09:02:00Z".parse().unwrap(),
    };
    desk.tell.send(News::Today(today)).unwrap();
    let text = desk.values();
    has(
        &text,
        &["23 Dec 2026", "close 271.00", "at 14:32, not final"],
    );
    // It counts in no average.
    has(&desk.screen(), &["200-day average none yet"]);
    desk.key(KeyCode::Left).key(KeyCode::Left);
    assert!(!desk.values().contains("not final"));
}

#[test]
fn the_chart_fits_every_window_and_every_history() {
    for count in [1, 6, 777] {
        let mut desk = charted();
        let company = desk.app.company.as_mut().unwrap();
        company.bars.drain(..777 - count);
        company.points.drain(..777 - count);
        for (width, height) in WINDOWS {
            for keys in [
                "y", "0", "0c", "cig", "aw", "am", "dx", "+++", "-----", "ifgx",
            ] {
                desk.press(keys).key(KeyCode::PageUp);
                let screen = desk.size(width, height);
                has(&screen, &["EXAMPLEIND", "22 Dec 2026", "O"]);
                desk.key(KeyCode::Left).key(KeyCode::Left);
                desk.size(width, height);
                desk.key(KeyCode::PageDown).key(KeyCode::Right);
                desk.size(width, height);
                let chart = desk.chart((width, height));
                desk.drag(RIGHT, chart.x, chart.right() - 1, chart.y);
                desk.size(width, height);
                desk.drag(LEFT, chart.x, chart.right() - 1, chart.y);
                desk.size(width, height);
            }
            desk.key(KeyCode::End);
            desk.press("dia");
        }
    }
}
