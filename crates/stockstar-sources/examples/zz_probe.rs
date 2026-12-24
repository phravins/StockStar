//! Checks that this computer can reach the sources and that StockStar
//! understands their answers. It stores nothing.
//!
//! - `zz_probe` reads the list of shares and ten years of prices of five large
//!   companies in India from Upstox. This needs no account.
//! - `zz_probe us` compares a year of prices of ten companies in the United
//!   States at Twelve Data and DoltHub. This needs the key for Twelve Data.
//! - `zz_probe india` prints the results of the five companies in India as
//!   Fincrux gives them, to compare them with the reports of the companies. This
//!   needs the key for Fincrux, and all five free requests of a day. With
//!   symbols after it, as in `india TCS`, it asks for these only.
//!
//! The keys are those that were saved in the dashboard. Run it with
//! `cargo run -p stockstar-sources --example zz_probe`.

use std::{collections::BTreeMap, error::Error};

use jiff::{Timestamp, ToSpan};
use rust_decimal::Decimal;
use stockstar_core::{Basis, Listing, Metric, PeriodLength, Venue, to_india_time};
use stockstar_sources::{
    dolthub::DoltHub,
    fincrux::Fincrux,
    key::{Key, Service},
    twelvedata::TwelveData,
    upstox::{Exchange, Upstox},
};

/// A bank, a lender, one with minority owners and two ordinary companies.
const COMPANIES: [(&str, &str); 5] = [
    ("HDFCBANK", "INE040A01034"),
    ("BAJFINANCE", "INE296A01032"),
    ("RELIANCE", "INE002A01018"),
    ("TATASTEEL", "INE081A01020"),
    ("TCS", "INE467B01029"),
];

const THERE: [&str; 10] = [
    "AAPL", "MSFT", "NVDA", "GOOGL", "WMT", "JPM", "KO", "XOM", "NFLX", "F",
];

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => prices_in_india().await,
        Some("us") => prices_in_the_us().await,
        Some("india") => results_in_india().await,
        Some(_) => Err("use `us`, `india` or nothing".into()),
    }
}

async fn prices_in_india() -> Result<()> {
    let upstox = Upstox::new()?;
    let last = to_india_time(Timestamp::now()).date().yesterday()?;
    let first = last.checked_sub(10.years())?;
    println!("{} shares on NSE", upstox.shares().await?.len());
    for (name, isin) in COMPANIES {
        let isin = isin.parse()?;
        let fetches = upstox
            .daily_prices(Exchange::Nse, &isin, first, last)
            .await?;
        let days: usize = fetches.iter().map(|fetch| fetch.bars.len()).sum();
        let held: usize = fetches.iter().map(|fetch| fetch.held.len()).sum();
        println!("{name}: {days} days, {held} held back");
    }
    Ok(())
}

async fn prices_in_the_us() -> Result<()> {
    let key = Key::of_user(Service::TwelveData).ok_or("there is no key for Twelve Data")?;
    let shares = Upstox::new()?.us_shares().await?;
    let wanted = |share: &&Listing| THERE.contains(&share.symbol.as_str());
    let shares: Vec<&Listing> = shares.iter().filter(wanted).collect();
    let ids: Vec<_> = shares.iter().map(|share| share.id.clone()).collect();
    // The open source is a day or two late.
    let last = to_india_time(Timestamp::now())
        .date()
        .checked_sub(4.days())?;
    let first = last.checked_sub(1.year())?;
    let dolthub = DoltHub::new()?;
    let mut there = dolthub
        .daily_prices(&ids, first, last, &BTreeMap::new())
        .await?;
    let twelvedata = TwelveData::new(key)?;
    for share in shares {
        let here = twelvedata.daily_prices(share, first, last).await?;
        let here = here.into_iter().flat_map(|fetch| fetch.bars);
        let other = there.pages.remove(&share.id).unwrap_or_default();
        let other = other.into_iter().flat_map(|fetch| fetch.bars);
        let other: BTreeMap<_, _> = other.map(|bar| (bar.day, bar.close)).collect();
        let (mut both, mut far, mut largest) = (0, 0, Decimal::ZERO);
        for bar in here {
            if let Some(close) = other.get(&bar.day) {
                let gap = (bar.close - close).abs() / close * Decimal::ONE_HUNDRED;
                both += 1;
                far += u32::from(gap > Decimal::ONE);
                largest = largest.max(gap);
            }
        }
        println!(
            "{}: {both} days in both of {}, {far} differ by more than 1%, the largest gap is {}%",
            share.symbol,
            other.len(),
            largest.round_dp(3)
        );
    }
    Ok(())
}

async fn results_in_india() -> Result<()> {
    let key = Key::of_user(Service::Fincrux).ok_or("there is no key for Fincrux")?;
    let fincrux = Fincrux::new(key)?;
    let wanted: Vec<String> = std::env::args().skip(2).collect();
    for (symbol, isin) in COMPANIES {
        if !wanted.is_empty() && !wanted.iter().any(|name| name == symbol) {
            continue;
        }
        let share = Listing {
            id: isin.parse()?,
            symbol: symbol.to_owned(),
            name: symbol.to_owned(),
            venue: Venue::NseAndBse,
            small: false,
            bse_code: None,
            cik: None,
        };
        let found = match fincrux.results(&share, Basis::Consolidated).await {
            Ok(found) => found,
            Err(error) => {
                println!("{symbol}: {error}");
                continue;
            }
        };
        let years = found.figures.iter().filter(|figure| {
            figure
                .period
                .length()
                .is_none_or(|l| l == PeriodLength::Year)
                && figure.metric != Metric::FaceValue
        });
        for figure in years {
            println!(
                "{symbol},{},{},{}",
                figure.period, figure.metric, figure.value
            );
        }
        for held in &found.held {
            println!(
                "{symbol} held back: {}: {}",
                held.metric.label(),
                held.reason
            );
        }
    }
    Ok(())
}
