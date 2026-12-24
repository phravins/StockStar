//! Turns the tables of the service into figures. Whatever does not fit the rest
//! is held back with a reason and is not used.

use std::collections::BTreeMap;

use jiff::{ToSpan, civil::Date};
use rust_decimal::Decimal;
use serde::Deserialize;
use stockstar_core::{
    Basis, CollectedResults, Currency, EntityKind, Figure, HeldFact, Listing, Metric, Period,
    SourceRecord, clean_text,
};

/// Amounts come in crore, which are ten million rupees.
const CRORE: Decimal = Decimal::from_parts(10_000_000, 0, 0, false, 0);
/// The years that are read. A rating looks at five, and the one before them
/// shows whether the number of shares has changed.
const YEARS: usize = 6;
/// An amount is used when its rounding hides no more than this part of it, so
/// one in whole crore from 10 on.
const HIDDEN: Decimal = Decimal::from_parts(5, 0, 0, false, 2);
/// The number of shares has to be known better, as P/B depends on it alone.
const HIDDEN_SHARES: Decimal = Decimal::from_parts(2, 0, 0, false, 2);
/// How far the two ways to count the shares may be apart, besides rounding.
const APART: Decimal = Decimal::from_parts(5, 0, 0, false, 2);

/// The rows of a table. The first one has the names of the columns, and each
/// row begins with its own name.
type Table = Vec<Vec<Cell>>;

#[derive(Deserialize)]
#[serde(untagged)]
enum Cell {
    Text(String),
    Number(serde_json::Number),
    Nothing(()),
}

/// The part of an answer that is used. Its names are those of the service.
#[derive(Deserialize)]
pub(super) struct Data {
    statement_type: Option<String>,
    #[serde(default)]
    top_ratios: BTreeMap<String, Cell>,
    #[serde(default, alias = "quarterly_results")]
    quaterly_results: Table,
    #[serde(default)]
    profit_and_loss: Table,
    #[serde(default)]
    balance_sheet: Table,
    #[serde(default)]
    cash_flows: Table,
}

/// A number as it was printed, and half a unit of its last digit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Printed {
    value: Decimal,
    half: Decimal,
}

impl Printed {
    fn read(cell: &Cell) -> Option<Self> {
        let text = match cell {
            Cell::Text(text) => text.clone(),
            Cell::Number(number) => number.to_string(),
            Cell::Nothing(()) => return None,
        };
        let text = text.trim().trim_start_matches('₹');
        let text = text.trim_end_matches('.').trim_end_matches("Cr");
        let text = text.trim().replace(',', "");
        let value = Decimal::from_str_exact(&text).ok()?;
        Some(Self {
            value,
            half: Decimal::new(5, value.scale() + 1),
        })
    }

    /// The part of the number that rounding can hide.
    fn hidden(&self) -> Decimal {
        let part = self.half.checked_div(self.value.abs());
        part.unwrap_or(Decimal::MAX)
    }

    fn rupees(&self) -> Option<Decimal> {
        self.value.checked_mul(CRORE)
    }
}

/// The end of the period of a column, and whether the period has an unusual
/// length, as in "Mar 2023 15m".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Column {
    end: Date,
    is_odd: bool,
}

impl Column {
    fn read(cell: &Cell) -> Option<Self> {
        let Cell::Text(text) = cell else { return None };
        let mut words = text.split_whitespace();
        let (month, year) = (words.next()?, words.next()?);
        let months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let month = (1_i8..).zip(months).find(|(_, name)| *name == month)?.0;
        let first = Date::new(year.parse().ok()?, month, 1).ok()?;
        Some(Self {
            end: first.last_of_month(),
            is_odd: words.next().is_some(),
        })
    }
}

/// The first day of a period with so many months.
fn start_of(end: Date, months: i32) -> Option<Date> {
    end.tomorrow().ok()?.checked_sub(months.months()).ok()
}

struct Sheet<'a> {
    columns: Vec<Option<Column>>,
    rows: Vec<(String, &'a [Cell])>,
}

impl<'a> Sheet<'a> {
    fn new(table: &'a Table) -> Self {
        let mut rows = table.iter();
        let header = rows.next().map_or(&[][..], Vec::as_slice);
        let rows = rows.filter_map(|row| {
            let (Cell::Text(name), cells) = row.split_first()? else {
                return None;
            };
            let name = name.trim_end_matches(['+', ' ', '\u{a0}']);
            Some((name.to_lowercase(), cells))
        });
        Self {
            columns: header.iter().skip(1).map(Column::read).collect(),
            rows: rows.collect(),
        }
    }

    fn has(&self, name: &str) -> bool {
        self.rows.iter().any(|(own, _)| own == name)
    }

    /// The number in the first row with one of these names.
    fn number(&self, names: &[&str], place: usize) -> Option<Printed> {
        let mut rows = self.rows.iter();
        let (_, cells) = rows.find(|(own, _)| names.contains(&own.as_str()))?;
        Printed::read(cells.get(place)?)
    }

    /// The columns whose period surely has so many months, because the one next
    /// to it ends as many months earlier or later.
    fn periods(&self, months: i32) -> Vec<(usize, Period)> {
        let end = |place: Option<usize>| self.columns.get(place?).copied().flatten();
        let columns = self.columns.iter().enumerate();
        let found = columns.filter_map(|(place, column)| {
            let column = column.filter(|column| !column.is_odd)?;
            let start = start_of(column.end, months)?;
            let fits = match place.checked_sub(1) {
                Some(before) => end(Some(before))?.end.tomorrow().ok()? == start,
                None => start_of(end(Some(1))?.end, months)? == column.end.tomorrow().ok()?,
            };
            let period = Period::duration(start, column.end).ok()?;
            fits.then_some((place, period))
        });
        found.collect()
    }

    fn place_of(&self, day: Date) -> Option<usize> {
        let is_it = |column: &Option<Column>| column.is_some_and(|column| column.end == day);
        self.columns.iter().position(is_it)
    }
}

struct Reader {
    figures: Vec<Figure>,
    held: Vec<HeldFact>,
}

impl Reader {
    fn add(&mut self, metric: Metric, period: Period, value: Decimal, tag: &str) {
        let currency = match metric.kind().is_count() {
            true => Currency::NONE,
            false => Currency::INR,
        };
        self.figures.push(Figure {
            metric,
            period,
            value: value.normalize(),
            currency,
            tag: tag.to_owned(),
        });
    }

    fn hold(&mut self, metric: Metric, period: Period, tag: &str, why: &str) {
        self.held.push(HeldFact {
            metric,
            tag: tag.to_owned(),
            reason: format!("{}: {why}", period.title()),
        });
    }

    /// An amount above zero counts only when its rounding is small. A loss is a
    /// loss, however it is rounded.
    fn add_large(&mut self, metric: Metric, period: Period, printed: Printed, tag: &str) {
        let is_loss = printed.value < Decimal::ZERO;
        match printed.rupees() {
            Some(value) if is_loss || printed.hidden() <= HIDDEN => {
                self.add(metric, period, value, tag);
            }
            _ => {
                let why =
                    "the service rounds to whole crore, and this amount is too small for that";
                self.hold(metric, period, tag, why);
            }
        }
    }
}

/// The paid-up capital on a day whose balance sheet has passed its checks.
type Capital = BTreeMap<Date, Printed>;

/// The number of shares, and the capital that it goes with.
struct Shares {
    count: Decimal,
    capital: Printed,
}

const SALES: [&str; 2] = ["sales", "revenue"];
const PROFIT: [&str; 1] = ["net profit"];
const PER_SHARE: [&str; 2] = ["eps in rs", "eps"];
const CAPITAL: [&str; 2] = ["equity capital", "share capital"];
const BORROWINGS: [&str; 2] = ["borrowings", "borrowing"];

pub(super) fn read(
    data: &Data,
    share: &Listing,
    basis: Basis,
    source: SourceRecord,
) -> Result<CollectedResults, String> {
    let other = |kind: &&String| !kind.eq_ignore_ascii_case(basis.code());
    if let Some(other) = data.statement_type.as_ref().filter(other) {
        return Err(format!("it has {} results", clean_text(other)));
    }
    let yearly = Sheet::new(&data.profit_and_loss);
    let quarterly = Sheet::new(&data.quaterly_results);
    let balance = Sheet::new(&data.balance_sheet);
    let cash = Sheet::new(&data.cash_flows);
    let entity_kind = kind_of(&yearly, &balance, &share.name);
    let sales = match entity_kind {
        EntityKind::Bank => Metric::InterestEarned,
        _ => Metric::Revenue,
    };
    let mut reader = Reader {
        figures: Vec::new(),
        held: Vec::new(),
    };

    let years = last(yearly.periods(12), YEARS);
    let mut quarters = quarterly.periods(3);
    if quarters.is_empty() {
        // Small companies report every half year.
        quarters = quarterly.periods(6);
    }
    for (sheet, periods) in [(&yearly, &years), (&quarterly, &quarters)] {
        for &(place, period) in periods {
            if let Some(printed) = sheet.number(&SALES, place) {
                reader.add_large(sales, period, printed, "Sales or Revenue");
            }
            if let Some(printed) = sheet.number(&PROFIT, place) {
                reader.add_large(Metric::NetProfit, period, printed, "Net Profit");
            }
        }
    }
    for (_, period) in &years {
        let place = cash.place_of(period.end());
        let names = ["cash from operating activity"];
        let printed = place.and_then(|place| cash.number(&names, place));
        if let Some(value) = printed.and_then(|printed| printed.rupees()) {
            let tag = "Cash from Operating Activity";
            reader.add(Metric::CashFromOperations, *period, value, tag);
        }
    }

    let capital = read_balance(&balance, &mut reader);
    let ratio = |name: &str| data.top_ratios.get(name).and_then(Printed::read);
    let market_value = ratio("Market Cap");
    if let Some((&day, &latest)) = capital.last_key_value() {
        let day = Period::Instant(day);
        let face_value = ratio("Face Value");
        match count(latest, face_value, market_value, ratio("Current Price")) {
            Ok(shares) => {
                let tag = "Equity Capital, Face Value and Market Cap";
                reader.add(Metric::SharesOutstanding, day, shares.count, tag);
                read_earnings(&yearly, &years, &capital, &shares, &mut reader);
            }
            Err(why) => reader.hold(Metric::SharesOutstanding, day, "Market Cap", &why),
        }
    }
    Ok(CollectedResults {
        share: share.id.clone(),
        entity_kind,
        basis,
        source,
        market_value: market_value.and_then(|value| value.rupees()),
        figures: reader.figures,
        held: reader.held,
    })
}

fn last<T>(mut list: Vec<T>, count: usize) -> Vec<T> {
    list.split_off(list.len().saturating_sub(count))
}

/// Lenders have a table with rows of their own.
fn kind_of(yearly: &Sheet, balance: &Sheet, name: &str) -> EntityKind {
    let is_named_bank = name.to_uppercase().contains("BANK");
    match yearly.has("financing profit") {
        true if is_named_bank && balance.has("deposits") => EntityKind::Bank,
        true => EntityKind::Nbfc,
        false => EntityKind::General,
    }
}

/// Reads the balance sheets that are equal on both sides and whose parts add up.
fn read_balance(balance: &Sheet, reader: &mut Reader) -> Capital {
    let mut found = Capital::new();
    let columns = balance.columns.iter().enumerate();
    let columns = columns.filter_map(|(place, column)| Some((place, (*column)?.end)));
    for (place, end) in last(columns.collect(), YEARS + 1) {
        let day = Period::Instant(end);
        let number = |names: &[&str]| balance.number(names, place);
        let (Some(capital), Some(reserves)) = (number(&CAPITAL), number(&["reserves"])) else {
            continue;
        };
        let both = [number(&["total liabilities"]), number(&["total assets"])];
        let [Some(owed), Some(owned)] = both else {
            let why = "one side of the balance sheet is missing";
            reader.hold(Metric::EquityOwners, day, "Total Liabilities", why);
            continue;
        };
        let borrowings = number(&BORROWINGS);
        let rest = [number(&["deposits"]), number(&["other liabilities"])];
        let parts = [Some(capital), Some(reserves), borrowings];
        let parts: Vec<Printed> = parts.into_iter().chain(rest).flatten().collect();
        let sum = parts
            .iter()
            .try_fold(Decimal::ZERO, |sum, part| sum.checked_add(part.value));
        // Each number may be rounded by half a unit.
        let rounding = parts.iter().map(|part| part.half).sum::<Decimal>() + owed.half;
        let gap = |a: Decimal, b: Decimal| a.checked_sub(b).map_or(Decimal::MAX, |gap| gap.abs());
        if gap(owed.value, owned.value) > owed.half + owned.half
            || sum.is_none_or(|sum| gap(sum, owed.value) > rounding)
        {
            let why =
                "the two sides of the balance sheet are not equal, or its parts do not add up";
            reader.hold(Metric::EquityOwners, day, "Total Liabilities", why);
            continue;
        }
        let equity = Printed {
            value: capital.value + reserves.value,
            half: capital.half + reserves.half,
        };
        let is_exact = equity.value < Decimal::ZERO || equity.hidden() <= HIDDEN;
        let amounts = (capital.rupees(), reserves.rupees(), equity.rupees());
        let (true, (Some(paid_up), Some(kept), Some(owners))) = (is_exact, amounts) else {
            let why = "the service rounds to whole crore, and the equity is too small for that";
            reader.hold(
                Metric::EquityOwners,
                day,
                "Equity Capital and Reserves",
                why,
            );
            continue;
        };
        reader.add(Metric::PaidUpEquity, day, paid_up, "Equity Capital");
        reader.add(Metric::ReservesAndSurplus, day, kept, "Reserves");
        let tag = "Equity Capital and Reserves";
        reader.add(Metric::EquityOwners, day, owners, tag);
        if let Some(value) = borrowings.and_then(|borrowed| borrowed.rupees()) {
            reader.add(Metric::Borrowings, day, value, "Borrowings");
        }
        found.insert(end, capital);
    }
    found
}

/// Counts the shares twice: the paid-up capital divided by the face value of
/// one, and what all of them cost divided by the price of one. When both agree,
/// the count that rounding blurs less is taken.
fn count(
    capital: Printed,
    face_value: Option<Printed>,
    market_value: Option<Printed>,
    price: Option<Printed>,
) -> Result<Shares, String> {
    let missing = "the service does not state the face value, the price and the market value";
    let (Some(face), Some(market), Some(price)) = (face_value, market_value, price) else {
        return Err(missing.to_owned());
    };
    let divide = |whole: Printed, one: Printed| {
        let count = whole.rupees()?.checked_div(one.value)?;
        (count > Decimal::ZERO).then_some(count)
    };
    let both = (divide(capital, face), divide(market, price));
    let (Some(by_capital), Some(by_market)) = both else {
        return Err("a value that gives the number of shares is zero".to_owned());
    };
    let blur = |parts: [Printed; 2]| {
        let [one, two] = parts.map(|part| part.hidden());
        one.checked_add(two).unwrap_or(Decimal::MAX)
    };
    // The face value is exact.
    let (capital_blur, market_blur) = (capital.hidden(), blur([market, price]));
    let (count, least) = match capital_blur <= market_blur {
        true => (by_capital, capital_blur),
        false => (by_market, market_blur),
    };
    if least > HIDDEN_SHARES {
        return Err("rounding hides too much of the number of shares".to_owned());
    }
    let ratio = by_market.checked_div(by_capital).unwrap_or(Decimal::MAX);
    let allowed = capital_blur
        .saturating_add(market_blur)
        .saturating_add(APART);
    if (ratio - Decimal::ONE).abs() > allowed {
        return Err(format!(
            "the market value gives {} times as many shares as the paid-up capital, as after new \
             shares or a bonus",
            ratio.round_dp(2).normalize()
        ));
    }
    Ok(Shares {
        count: count.round(),
        capital,
    })
}

/// Reads the earnings per share, and works out from them what belongs to the
/// company's own shareholders. The net profit of the service includes the part
/// of minority holders.
fn read_earnings(
    yearly: &Sheet,
    years: &[(usize, Period)],
    capital: &Capital,
    shares: &Shares,
    reader: &mut Reader,
) {
    for &(place, year) in years {
        let number = |names: &[&str]| yearly.number(names, place);
        let (Some(per_share), Some(profit)) = (number(&PER_SHARE), number(&PROFIT)) else {
            continue;
        };
        let Some(then) = capital.get(&year.end()) else {
            continue;
        };
        let tag = "EPS in Rs";
        // Between then and now, a bonus would leave it open which number of
        // shares the earnings are for.
        let growth = shares.capital.value.checked_div(then.value);
        let growth = growth.unwrap_or(Decimal::MAX);
        if (growth - Decimal::ONE).abs() > APART + then.hidden().min(APART) {
            let why = "the number of shares has changed a lot since, so it is not clear for how \
                       many the earnings per share were worked out";
            reader.hold(Metric::BasicEps, year, tag, why);
            continue;
        }
        let owners = per_share.value.checked_mul(shares.count);
        let (Some(owners), Some(whole)) = (owners, profit.rupees()) else {
            continue;
        };
        // Minority holders can own a large part, but not most of it.
        let rounding = (profit.half * CRORE) + per_share.half * shares.count;
        let allowed = whole.abs() / Decimal::TWO + rounding;
        if (owners - whole).abs() > allowed {
            let why = "the earnings per share do not fit the profit and the number of shares";
            reader.hold(Metric::BasicEps, year, tag, why);
            continue;
        }
        reader.add(Metric::BasicEps, year, per_share.value, tag);
        let before = start_of(year.end(), 12).and_then(|start| start.yesterday().ok());
        let before = before.and_then(|day| capital.get(&day));
        let is_steady = before.is_some_and(|before| before.value == then.value);
        if is_steady && per_share.hidden() <= HIDDEN {
            let tag = "EPS in Rs times the number of shares";
            reader.add(Metric::NetProfitOwners, year, owners.round(), tag);
        } else {
            let why = "the number of shares changed in this year, so the earnings per share do not \
                       give it";
            reader.hold(Metric::NetProfitOwners, year, tag, why);
        }
    }
}
