//! Tests the rules of the stars on past years.
//!
//! It takes companies from the list of the exchanges in the United States, in
//! an order that has nothing to do with how they did. A company counts if the
//! public's shares were worth 300 million dollars or more in 2018, before the
//! first tested day. On the first of December of each year it rates them with
//! nothing but the results that were filed by then, and looks at the year after.
//!
//! The rule for a change, written down before the first result was seen: it does
//! not stay if it makes the stars worse in the first half of the companies and
//! the second half confirms that. Worse means that the points fit the year after
//! less well, for the price and for losses taken together.
//!
//! What it cannot see: companies that have left the exchanges since, dividends,
//! and companies from other countries, which do not file what their shares are
//! worth.
//!
//! - `zz_backtest fetch 120` gets the data of so many companies into
//!   `target/backtest`, which is not part of the repository. With the key for
//!   Twelve Data that the dashboard saved, the prices take a quarter of an hour
//!   and one request for each company. Without it they take more than an hour. It
//!   can be stopped and started again.
//! - `zz_backtest reasons` says how many companies get stars today, and why the
//!   others do not, from their results alone.
//! - `zz_backtest` alone prints what became of the stars.
//!
//! Run it with `cargo run --release -p stockstar-tui --example zz_backtest`. It
//! keeps its data in another folder if `BACKTEST_FOLDER` names one.

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use jiff::{Timestamp, ToSpan, civil::Date};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use stockstar_core::{
    Basis, Currency, DailyBar, EntityKind, HeldBar, Listing, Market, Metric, Period, PeriodLength,
    ShareId, SourceKind, StoredFigure, new_owner_since, out_of_place,
    rating::{Assessment, Evidence, Factor, Measure, Score, UsShare, Verdict, YEARS, assess},
};
use stockstar_sources::{
    dolthub::{DoltHub, MOST_SYMBOLS, Split as CountedSplit},
    ecb::Ecb,
    key::{Key, Service},
    sec::{Filed, Sec},
    twelvedata::TwelveData,
    upstox::Upstox,
};
use stockstar_store::{CompanySummary, PriceUpdate, Store};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const FIRST_YEAR: i16 = 2019;
const LAST_YEAR: i16 = 2025;
/// Three years before the first tested day.
const FIRST_PRICE: Date = Date::constant(2016, 12, 1);
const LEAST_FLOAT: i64 = 300_000_000;
/// The days that five questions side by side cover, and the days of the step
/// before that are asked for again.
const STEP_DAYS: i32 = 650;
const DAYS_TWICE: i32 = 10;
/// How many companies `reasons` looks at.
const SAMPLE: usize = 300;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let folder = std::env::var_os("BACKTEST_FOLDER").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/backtest"),
        PathBuf::from,
    );
    fs::create_dir_all(&folder)?;
    let mut store = Store::open(&folder.join("backtest.db"))?;
    let words: Vec<String> = std::env::args().skip(1).collect();
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["fetch", count] => fetch(&mut store, &folder, count.parse()?).await,
        ["reasons"] => reasons(&store),
        [] => report(&store, &folder),
        _ => Err("use `fetch 120`, `reasons` or nothing".into()),
    }
}

/// A number that depends on the symbol alone, to put the companies in an order
/// that is always the same and says nothing about them.
fn lot(share: &ShareId) -> u64 {
    let bytes = share.as_str().bytes();
    bytes.fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        let mixed = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        mixed ^ (mixed >> 29)
    })
}

fn in_order(store: &Store) -> Result<Vec<Listing>> {
    let mut shares = store.listings(Market::UnitedStates)?;
    shares.retain(|share| share.cik.is_some());
    shares.sort_by_key(|share| lot(&share.id));
    // One share for each company.
    let mut seen = BTreeSet::new();
    shares.retain(|share| seen.insert(share.cik));
    Ok(shares)
}

async fn fetch(store: &mut Store, folder: &Path, count: usize) -> Result<()> {
    let now = Timestamp::now();
    if store.listings_date(Market::UnitedStates)?.is_none() {
        let shares = Upstox::new()?.us_shares().await?;
        store.save_listings(Market::UnitedStates, &shares, now)?;
        store.save_rates(&Ecb::new()?.rates().await?)?;
    }
    let sec = Sec::new()?;
    let mut chosen: Vec<Listing> = Vec::new();
    let looked_at = folder.join("looked-at.txt");
    let known = fs::read_to_string(&looked_at).unwrap_or_default();
    let known: BTreeSet<&str> = known.lines().collect();
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&looked_at)?;
    for (place, share) in in_order(store)?.into_iter().enumerate() {
        if chosen.len() >= count && place >= SAMPLE {
            break;
        }
        if !known.contains(share.id.as_str()) {
            match sec.filings(&share).await {
                Ok(Filed { filings, newer }) => {
                    store.replace_filings(&filings, newer.as_ref())?;
                }
                Err(error) => println!("{}: {error}", share.symbol),
            }
            writeln!(log, "{}", share.id)?;
        }
        if chosen.len() < count && was_large(store, &share.id)? {
            chosen.push(share);
        }
    }
    println!("{} companies are chosen", chosen.len());

    let dolthub = DoltHub::new()?;
    if let Some(key) = Key::of_user(Service::TwelveData) {
        let twelvedata = TwelveData::new(key)?;
        let fast = fetch_fast(store, &twelvedata, &chosen);
        let (prices, splits) = tokio::join!(fast, fetch_splits(folder, &dolthub, &chosen));
        return prices.and(splits);
    }
    let ids: Vec<ShareId> = chosen.into_iter().map(|share| share.id).collect();
    for group in ids.chunks(MOST_SYMBOLS) {
        fetch_prices(store, folder, &dolthub, group).await?;
    }
    Ok(())
}

/// Gets all prices of each company with one request to Twelve Data.
async fn fetch_fast(store: &mut Store, twelvedata: &TwelveData, chosen: &[Listing]) -> Result<()> {
    let last = Date::constant(LAST_YEAR + 1, 12, 20);
    for (place, share) in chosen.iter().enumerate() {
        let history = store.price_history(&share.id)?;
        let is_there = history.as_ref().is_some_and(|history| {
            history.source == Some(SourceKind::TwelveData) && history.asked_from <= FIRST_PRICE
        });
        if is_there {
            continue;
        }
        let place = format!("{} of {}: {}", place + 1, chosen.len(), share.symbol);
        let fetches = match twelvedata.daily_prices(share, FIRST_PRICE, last).await {
            Ok(fetches) => fetches,
            Err(error) if error.is_about_the_share() => {
                println!("{place}: {error}");
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let days: usize = fetches.iter().map(|fetch| fetch.bars.len()).sum();
        let update = PriceUpdate {
            asked_from: FIRST_PRICE,
            asked_to: last,
            wanted_from: None,
            fetches,
            other_closes: BTreeMap::new(),
            disputed: Vec::new(),
            replace: history.is_some(),
            rescaled_on: None,
        };
        store.save_prices(&share.id, &update)?;
        println!("{place}: {days} days");
    }
    Ok(())
}

/// Asks the open source for the splits since the first day, which it tells with
/// the prices of a few days.
async fn fetch_splits(folder: &Path, dolthub: &DoltHub, chosen: &[Listing]) -> Result<()> {
    let ids: Vec<ShareId> = chosen.iter().map(|share| share.id.clone()).collect();
    let to = FIRST_PRICE.saturating_add(14.days());
    for group in ids.chunks(MOST_SYMBOLS) {
        let mut tries = 3;
        let found = loop {
            tries -= 1;
            match dolthub
                .daily_prices(group, FIRST_PRICE, to, &BTreeMap::new())
                .await
            {
                Ok(found) => break found,
                Err(error) if tries > 0 => println!("splits from {}: {error}", group[0]),
                Err(error) => return Err(error.into()),
            }
        };
        note_splits(folder, &found.splits)?;
        println!("the splits of {} and others are there", group[0]);
    }
    Ok(())
}

fn note_splits(folder: &Path, found: &BTreeMap<ShareId, Vec<CountedSplit>>) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("splits.csv"))?;
    for (share, counted) in found {
        for split in counted {
            writeln!(file, "{share},{},{}", split.day, split.factor)?;
        }
    }
    Ok(())
}

/// Gets the prices of a few companies, the newest years first. Every step is
/// stored, so that a run that is stopped goes on from there.
async fn fetch_prices(
    store: &mut Store,
    folder: &Path,
    dolthub: &DoltHub,
    group: &[ShareId],
) -> Result<()> {
    let mut tries = 3;
    while tries > 0 {
        let mut last = Date::constant(LAST_YEAR + 1, 12, 20);
        let mut stored = BTreeMap::new();
        for share in group {
            if let Some(history) = store.price_history(share)? {
                last = last.min(history.asked_from);
                stored.insert(share.clone(), store.prices_since(share, Date::MIN)?);
            }
        }
        if last <= FIRST_PRICE {
            return Ok(());
        }
        // A few days are asked for twice, which shows the scale of the prices.
        let to = match stored.is_empty() {
            true => last,
            false => last.saturating_add(DAYS_TWICE.days()),
        };
        let from = last.saturating_sub(STEP_DAYS.days()).max(FIRST_PRICE);
        let found = match dolthub.daily_prices(group, from, to, &stored).await {
            Ok(found) if found.since < last => found,
            Ok(_) => {
                tries -= 1;
                continue;
            }
            Err(error) => {
                println!("{} to {to}: {error}", group[0]);
                tries -= 1;
                continue;
            }
        };
        tries = 3;
        note_splits(folder, &found.splits)?;
        for (share, fetches) in found.pages {
            let update = PriceUpdate {
                asked_from: found.since,
                asked_to: to,
                wanted_from: (found.since > FIRST_PRICE).then_some(FIRST_PRICE),
                fetches,
                other_closes: BTreeMap::new(),
                disputed: Vec::new(),
                replace: false,
                rescaled_on: None,
            };
            store.save_prices(&share, &update)?;
        }
        let place = group[0].as_str();
        println!(
            "{}: {place} and others from {}",
            Timestamp::now(),
            found.since
        );
    }
    Ok(())
}

/// Whether the shares of the public were worth enough in 2018, as filed by the
/// first tested day.
fn was_large(store: &Store, share: &ShareId) -> Result<bool> {
    let day = Date::constant(FIRST_YEAR, 12, 1);
    let figures = store.figures(share, Basis::Consolidated, Some(day))?;
    let is_rated = kind_of(store, share)?
        .is_some_and(|kind| !matches!(kind, EntityKind::Reit | EntityKind::Fund));
    let is_large = figures.iter().any(|stored| {
        let figure = &stored.figure;
        figure.metric == Metric::PublicFloat
            && figure.period.end().year() == FIRST_YEAR - 1
            && figure.value >= Decimal::from(LEAST_FLOAT)
    });
    Ok(is_rated && is_large)
}

fn kind_of(store: &Store, share: &ShareId) -> Result<Option<EntityKind>> {
    let found = store.find_companies(share.as_str())?;
    Ok(found.first().and_then(|company| company.entity_kind))
}

struct Split {
    day: Date,
    factor: Decimal,
}

/// A company with all that is known of it today.
struct Company {
    summary: CompanySummary,
    listing: Listing,
    bars: Vec<DailyBar>,
    splits: Vec<Split>,
}

/// The rating on one past day, and what came after it.
struct Case {
    /// Which half of the companies it belongs to.
    half: usize,
    day: Date,
    /// By the old and the new rules, and by the two changes alone.
    points: [f64; RULES.len()],
    lost: bool,
    /// The change of the price in the year after, in percent.
    change: f64,
    /// Whether the next yearly results were a loss.
    next_loss: Option<bool>,
    measures: BTreeMap<&'static str, f64>,
}

const RULES: [&str; 4] = [
    "Old rules",
    "Old rules with cash behind the profit",
    "Growth over all years",
    "New rules",
];

fn report(store: &Store, folder: &Path) -> Result<()> {
    let mut splits: BTreeMap<ShareId, Vec<Split>> = BTreeMap::new();
    for line in fs::read_to_string(folder.join("splits.csv"))?.lines() {
        let parts: Vec<&str> = line.split(',').collect();
        let [share, day, factor] = parts[..] else {
            return Err("splits.csv is broken".into());
        };
        let own = splits.entry(share.parse()?).or_default();
        let split = Split {
            day: day.parse()?,
            factor: factor.parse()?,
        };
        // Days that were asked for twice can show a split twice.
        let is_known = |other: &Split| {
            other.factor == split.factor && (other.day - split.day).get_days().abs() <= 60
        };
        if !own.iter().any(is_known) {
            own.push(split);
        }
    }
    let mut cases = Vec::new();
    let mut without = BTreeMap::new();
    let mut companies = 0;
    for listing in in_order(store)? {
        let history = store.price_history(&listing.id)?;
        if history.is_none_or(|history| history.asked_from > FIRST_PRICE) {
            continue;
        }
        let Some(summary) = store.find_companies(listing.id.as_str())?.pop() else {
            continue;
        };
        let company = Company {
            summary,
            bars: good_bars(store, &listing.id)?,
            splits: splits.remove(&listing.id).unwrap_or_default(),
            listing,
        };
        for year in FIRST_YEAR..=LAST_YEAR {
            let day = Date::constant(year, 12, 1);
            match case(store, &company, day)? {
                Ok(case) => cases.push(Case {
                    half: companies % 2,
                    ..case
                }),
                Err(reason) => *without.entry(reason).or_insert(0) += 1,
            }
        }
        companies += 1;
    }
    println!(
        "{companies} companies, {} ratings on past days",
        cases.len()
    );
    println!("\nNo rating on a past day, by the first reason:");
    print_counts(without);
    for (half, name) in ["Half to choose with", "Half to confirm with"]
        .iter()
        .enumerate()
    {
        println!("\n## {name}");
        let own: Vec<&Case> = cases.iter().filter(|case| case.half == half).collect();
        print_half(&own);
    }
    println!("\n## All");
    print_half(&cases.iter().collect::<Vec<_>>());
    Ok(())
}

/// The prices without the ones that cannot belong to this share.
fn good_bars(store: &Store, share: &ShareId) -> Result<Vec<DailyBar>> {
    let mut bars = store.prices_since(share, Date::MIN)?;
    let days: Vec<Date> = bars.iter().map(|bar| bar.day).collect();
    if let Some(start) = new_owner_since(&days) {
        bars.retain(|bar| bar.day >= start);
    }
    let odd = out_of_place(&bars, &[], Market::UnitedStates);
    let odd: BTreeSet<Date> = odd.iter().map(|held: &HeldBar| held.day).collect();
    bars.retain(|bar| !odd.contains(&bar.day));
    Ok(bars)
}

/// Rates a company on a past day. Without stars it gives the reason.
fn case(store: &Store, company: &Company, day: Date) -> Result<std::result::Result<Case, String>> {
    let share = &company.listing.id;
    let figures = store.figures(share, Basis::Consolidated, Some(day))?;
    // Prices as they stood then: later splits were not known.
    let later = company.splits.iter().filter(|split| split.day > day);
    let factor: Decimal = later.map(|split| split.factor).product();
    let first = day.saturating_sub((YEARS as i64).years());
    let mut bars: Vec<DailyBar> = company
        .bars
        .iter()
        .filter(|bar| (first..=day).contains(&bar.day))
        .cloned()
        .collect();
    for bar in &mut bars {
        for price in [&mut bar.open, &mut bar.high, &mut bar.low, &mut bar.close] {
            *price *= factor;
        }
    }
    let Some(kind) = company.summary.entity_kind else {
        return Ok(Err("the kind is not known".into()));
    };
    let filings = store.filings(share)?;
    let yearly = filings
        .iter()
        .filter(|filing| filing.filed.date <= day && filing.audited == Some(true));
    let form = yearly
        .max_by_key(|filing| filing.period.end())
        .and_then(|filing| filing.form.as_deref())
        .map(|form| form.trim_end_matches("/A"));
    let known = company.splits.iter().map(|split| split.day);
    let assessment = assess(&Evidence {
        kind,
        basis: Basis::Consolidated,
        figures: &figures,
        prices: &bars,
        prices_to: Some(day),
        service: None,
        rescaled_on: known.filter(|split| *split <= day).max(),
        today: day,
        us: Some(UsShare {
            name: &company.listing.name,
            yearly_form: form,
            newer: None,
            rate: None,
        }),
    });
    let (points, lost) = match &assessment.verdict {
        Verdict::NotRated { reasons } => {
            let first = reasons.first().map_or("", String::as_str);
            return Ok(Err(in_general(first)));
        }
        Verdict::Rated { .. } => (all_points(&assessment, &figures), lost(&assessment)),
    };
    let end = day.saturating_add(1.year());
    let close = |day: Date| {
        let bars = company.bars.iter().rev();
        let mut bars = bars.skip_while(|bar| bar.day > day);
        bars.next()
            .filter(|bar| (day - bar.day).get_days() <= 14)
            .and_then(|bar| bar.close.to_f64())
    };
    let (Some(now), Some(then), Some(points)) = (close(day), close(end), points) else {
        return Ok(Err("no price one year later".into()));
    };
    let measures = scores(&assessment)
        .map(|score| (score.measure.label(), f64::from(score.points)))
        .collect();
    Ok(Ok(Case {
        half: 0,
        day,
        points,
        lost,
        change: (then / now - 1.0) * 100.0,
        next_loss: next_loss(store, share, &assessment)?,
        measures,
    }))
}

fn scores(assessment: &Assessment) -> impl Iterator<Item = &Score> {
    assessment.factors.iter().flat_map(|factor| &factor.scores)
}

fn lost(assessment: &Assessment) -> bool {
    matches!(assessment.verdict, Verdict::Rated { capped, .. } if capped)
}

/// Whether the year after the rated one ended with a loss, as known today.
fn next_loss(store: &Store, share: &ShareId, assessment: &Assessment) -> Result<Option<bool>> {
    let Some(rated) = assessment.year else {
        return Ok(None);
    };
    let figures = store.figures(share, Basis::Consolidated, None)?;
    let next = figures.iter().map(|stored| &stored.figure).find(|figure| {
        matches!(figure.metric, Metric::NetProfitOwners | Metric::NetProfit)
            && figure.period.length() == Some(PeriodLength::Year)
            && figure.period.start() == rated.end().tomorrow().ok()
    });
    Ok(next.map(|figure| figure.value < Decimal::ZERO))
}

/// The points by each of the [`RULES`], or nothing if the old ones could not
/// rate the company.
fn all_points(assessment: &Assessment, figures: &[StoredFigure]) -> Option<[f64; RULES.len()]> {
    let find = |measure| scores(assessment).find(|score| score.measure == measure);
    let own = |measure| find(measure).map(|score| f64::from(score.points));
    let revenue = find(Measure::RevenueGrowth)?;
    let profit = find(Measure::ProfitGrowth)?;
    let old_revenue = one_year(revenue, figures, [0.0, 5.0, 10.0, 15.0])?;
    let old_profit = one_year(profit, figures, [0.0, 5.0, 10.0, 20.0])?;
    let equity = own(Measure::ReturnOnEquity)?;
    let cash = own(Measure::CashBehindProfit);
    let mean = |parts: &[Option<f64>]| {
        let parts: Vec<f64> = parts.iter().flatten().copied().collect();
        parts.iter().sum::<f64>() / parts.len() as f64
    };
    let new = [own(Measure::RevenueGrowth), own(Measure::ProfitGrowth)];
    let old = [Some(old_revenue), Some(old_profit)];
    let results = [
        mean(&[old[0], old[1], Some(equity)]),
        mean(&[old[0], old[1], Some(equity), cash]),
        mean(&[new[0], new[1], Some(equity)]),
        mean(&[new[0], new[1], Some(equity), cash]),
    ];
    let mut others = 0.0;
    for factor in &assessment.factors {
        if factor.factor != Factor::Performance {
            others += factor.points?.to_f64()? * f64::from(factor.factor.weight());
        }
    }
    let weight = f64::from(Factor::Performance.weight());
    Some(results.map(|points| (points * weight + others) / 100.0))
}

/// The points for the change in the latest year alone, as before.
fn one_year(score: &Score, figures: &[StoredFigure], steps: [f64; 4]) -> Option<f64> {
    let now = &score.figures.first()?.figure;
    let ends = now.period.start()?.yesterday().ok()?;
    let is_before =
        |period: &Period| period.end() == ends && period.length() == Some(PeriodLength::Year);
    let mut figures = figures.iter().map(|stored| &stored.figure);
    let before = figures.find(|f| f.metric == now.metric && is_before(&f.period))?;
    let (now, before) = (now.value.to_f64()?, before.value.to_f64()?);
    Some(match (before > 0.0, now > 0.0) {
        (true, true) => {
            let change = (now / before - 1.0) * 100.0;
            1.0 + steps.iter().filter(|step| change >= **step).count() as f64
        }
        (false, true) => 3.0,
        _ => 1.0,
    })
}

fn stars(points: f64, lost: bool) -> usize {
    let stars = (points + 1e-9).round().clamp(1.0, 5.0) as usize;
    if lost { stars.min(2) } else { stars }
}

fn print_half(cases: &[&Case]) {
    println!("{} ratings", cases.len());
    println!("\nHow well the order of the points fits the order of the year after, as the average");
    println!(
        "over the tested days (1 is perfect, 0 is chance). The difference to the old rules has"
    );
    println!("its standard error: what is smaller than twice that can be chance.");
    println!(
        "\n  {:<40}{:>8}{:>22}{:>10}{:>22}",
        "", "Price", "Difference", "No loss", "Difference"
    );
    let price = |case: &Case| Some(case.change);
    let no_loss = |case: &Case| case.next_loss.map(|loss| f64::from(u8::from(!loss)));
    let row = |name: &str, points: &dyn Fn(&Case) -> Option<f64>| {
        let old = |case: &Case| points(case).and(Some(case.points[0]));
        let mut line = format!("  {name:<40}");
        for (wide, outcome) in [(8, &price as &dyn Fn(&Case) -> Option<f64>), (10, &no_loss)] {
            let (own, old) = (fit(cases, points, outcome), fit(cases, &old, outcome));
            let gaps: Vec<f64> = own.iter().zip(&old).map(|(own, old)| own - old).collect();
            let gap = format!("{:+.3} ± {:.3}", mean(&gaps), error(&gaps));
            line += &format!("{:>wide$.3}{gap:>22}", mean(&own));
        }
        println!("{line}");
    };
    for (index, name) in RULES.iter().enumerate() {
        row(name, &|case| Some(case.points[index]));
    }
    println!("\n  Each measure of the new rules alone:");
    let names: BTreeSet<&str> = cases
        .iter()
        .flat_map(|c| c.measures.keys().copied())
        .collect();
    for name in names {
        row(name, &|case| case.measures.get(name).copied());
    }
    for index in [0, RULES.len() - 1] {
        println!("\n{}, the year after the rating:", RULES[index]);
        println!(
            "  {:<8}{:>8}{:>16}{:>18}{:>16}{:>16}",
            "Stars",
            "Ratings",
            "Median change",
            "Better than half",
            "Fell over 30%",
            "Loss next year"
        );
        for count in 1..=5 {
            let own = cases.iter().copied();
            let own = own.filter(|case| stars(case.points[index], case.lost) == count);
            let own: Vec<&Case> = own.collect();
            if !own.is_empty() {
                print_stars(count, &own, cases);
            }
        }
    }
}

fn print_stars(count: usize, own: &[&Case], all: &[&Case]) {
    let percent = |part: usize, whole: usize| 100.0 * part as f64 / whole.max(1) as f64;
    let middle = |day: Date| {
        let same_day = all.iter().filter(|case| case.day == day);
        median(same_day.map(|case| case.change).collect())
    };
    let better = own.iter().filter(|case| case.change > middle(case.day));
    let fell = own.iter().filter(|case| case.change < -30.0).count();
    let known: Vec<bool> = own.iter().filter_map(|case| case.next_loss).collect();
    let losses = known.iter().filter(|loss| **loss).count();
    println!(
        "  {count:<8}{:>8}{:>15.1}%{:>17.0}%{:>15.0}%{:>15.0}%",
        own.len(),
        median(own.iter().map(|case| case.change).collect()),
        percent(better.count(), own.len()),
        percent(fell, own.len()),
        percent(losses, known.len()),
    );
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    match values.len() {
        0 => f64::NAN,
        count if count % 2 == 1 => values[count / 2],
        count => f64::midpoint(values[count / 2 - 1], values[count / 2]),
    }
}

/// The rank correlation of the points with what came after, for each tested day.
fn fit(
    cases: &[&Case],
    points: &dyn Fn(&Case) -> Option<f64>,
    outcome: &dyn Fn(&Case) -> Option<f64>,
) -> Vec<f64> {
    let days: BTreeSet<Date> = cases.iter().map(|case| case.day).collect();
    let of_day = |day: &Date| {
        let same_day = cases.iter().filter(|case| case.day == *day);
        let pairs = same_day.filter_map(|case| Some((points(case)?, outcome(case)?)));
        let (points, outcomes): (Vec<f64>, Vec<f64>) = pairs.unzip();
        correlation(&ranks(&points), &ranks(&outcomes)).unwrap_or(0.0)
    };
    days.iter().map(of_day).collect()
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len().max(1) as f64
}

/// The standard error of the mean.
fn error(values: &[f64]) -> f64 {
    let mean = mean(values);
    let squares: f64 = values.iter().map(|value| (value - mean).powi(2)).sum();
    let count = values.len() as f64;
    (squares / (count - 1.0).max(1.0) / count.max(1.0)).sqrt()
}

/// The place of each value; equal ones share the middle of their places.
fn ranks(values: &[f64]) -> Vec<f64> {
    let place = |value: &f64| {
        let less = values.iter().filter(|other| *other < value).count();
        let same = values.iter().filter(|other| *other == value).count();
        less as f64 + (same as f64 - 1.0) / 2.0
    };
    values.iter().map(place).collect()
}

fn correlation(a: &[f64], b: &[f64]) -> Option<f64> {
    let count = a.len() as f64;
    if a.len() < 5 {
        return None;
    }
    let (mean_a, mean_b) = (a.iter().sum::<f64>() / count, b.iter().sum::<f64>() / count);
    let pairs = || a.iter().zip(b).map(|(a, b)| (a - mean_a, b - mean_b));
    let both: f64 = pairs().map(|(a, b)| a * b).sum();
    let (own_a, own_b): (f64, f64) =
        pairs().fold((0.0, 0.0), |(x, y), (a, b)| (x + a * a, y + b * b));
    let size = (own_a * own_b).sqrt();
    (size > 0.0).then(|| both / size)
}

/// A reason without the numbers and names of one company.
fn in_general(reason: &str) -> String {
    let words = reason.split_whitespace();
    let kept = words.filter(|word| !word.chars().any(|c| c.is_ascii_digit()));
    let text = kept.collect::<Vec<_>>().join(" ");
    let end = text
        .char_indices()
        .nth(90)
        .map_or(text.len(), |(end, _)| end);
    text[..end].to_owned()
}

fn print_counts(counts: BTreeMap<String, i32>) {
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    for (reason, count) in counts {
        println!("{count:>6}  {reason}");
    }
}

/// How many of the first companies get stars today. Their price is made up from
/// the filed value of the public's shares, so only the results decide.
fn reasons(store: &Store) -> Result<()> {
    let today = Date::constant(LAST_YEAR + 1, 12, 22);
    let mut counts = BTreeMap::new();
    let mut left_out = BTreeMap::new();
    let (mut rated, mut all) = (0, 0);
    for listing in in_order(store)?.into_iter().take(SAMPLE) {
        all += 1;
        let mut add = |reason: String| *counts.entry(reason).or_insert(0) += 1;
        let Some(company) = store.find_companies(listing.id.as_str())?.pop() else {
            add("the SEC has no results in its open data".into());
            continue;
        };
        let figures = store.figures(&listing.id, Basis::Consolidated, None)?;
        let latest = |metric| {
            let own = figures.iter().map(|stored| &stored.figure);
            let own = own.filter(|figure| figure.metric == metric);
            own.max_by_key(|figure| figure.period.end())
        };
        let shares = latest(Metric::SharesOutstanding).or(latest(Metric::AverageShares));
        let value = latest(Metric::PublicFloat).filter(|float| float.value > Decimal::ZERO);
        let price = value.zip(shares);
        let price = price.and_then(|(value, shares)| value.value.checked_div(shares.value));
        let price = price.filter(|price| *price > Decimal::ZERO);
        let bars = flat(price.unwrap_or(Decimal::TEN), today);
        let profit = latest(Metric::NetProfit).or(latest(Metric::NetProfitOwners));
        let books = profit.map(|figure| figure.currency);
        let rate = match books.filter(|currency| *currency != Currency::USD) {
            Some(currency) => store.dollar_rate(currency)?,
            None => None,
        };
        let Some(kind) = company.entity_kind else {
            add("the kind is not known".into());
            continue;
        };
        let assessment = assess(&Evidence {
            kind,
            basis: Basis::Consolidated,
            figures: &figures,
            prices: &bars,
            prices_to: Some(today),
            service: None,
            rescaled_on: None,
            today,
            us: Some(UsShare {
                name: &listing.name,
                yearly_form: company.yearly_form.as_deref(),
                newer: company.newer.as_ref(),
                rate: rate.as_ref(),
            }),
        });
        for left in &assessment.left_out {
            *left_out.entry(left.measure.label().to_owned()).or_insert(0) += 1;
        }
        match assessment.verdict {
            Verdict::Rated { .. } => rated += 1,
            Verdict::NotRated { reasons } => {
                add(in_general(&reasons[0]));
                println!("{:<8}{}", listing.symbol, reasons.join(" | "));
            }
        }
    }
    println!("\n{rated} of {all} companies get stars from their results\n\nThe others:");
    print_counts(counts);
    println!("\nLeft-out measures:");
    print_counts(left_out);
    Ok(())
}

fn flat(price: Decimal, last: Date) -> Vec<DailyBar> {
    let first = last.saturating_sub((YEARS as i64).years());
    let days = first.series(1.day()).take_while(|day| *day <= last);
    let bar = |day| DailyBar {
        day,
        open: price,
        high: price,
        low: price,
        close: price,
        volume: 1,
    };
    days.map(bar).collect()
}
