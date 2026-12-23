//! Checks that this computer can reach Upstox and that StockStar understands
//! its answers, by reading the list of shares and ten years of prices of
//! five large companies. It needs no account and stores nothing.
//!
//! Run it with `cargo run -p stockstar-sources --example zz_probe`.

use std::error::Error;

use jiff::{Timestamp, ToSpan};
use stockstar_core::to_india_time;
use stockstar_sources::upstox::{Exchange, Upstox};

const COMPANIES: [(&str, &str); 5] = [
    ("Reliance Industries", "INE002A01018"),
    ("Infosys", "INE009A01021"),
    ("Tata Steel", "INE081A01020"),
    ("HDFC Bank", "INE040A01034"),
    ("Bajaj Finance", "INE296A01032"),
];

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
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
