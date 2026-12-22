//! Checks that this computer can reach Upstox, by reading a few days of one
//! company's prices. It needs no account and stores nothing.
//!
//! Run it with `cargo run -p stockstar-sources --example zz_probe`.

use std::error::Error;

use jiff::civil::date;
use stockstar_sources::upstox::Upstox;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    // Reliance Industries, around its bonus issue of October 2024.
    let isin = "INE002A01018".parse()?;
    let (first, last) = (date(2024, 10, 24), date(2024, 10, 31));
    for fetch in Upstox::new()?.daily_prices(&isin, first, last).await? {
        for bar in fetch.bars {
            println!("{}  {}", bar.day, bar.close);
        }
    }
    Ok(())
}
