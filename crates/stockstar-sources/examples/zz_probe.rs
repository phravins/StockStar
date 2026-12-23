//! Checks that this computer can reach Upstox and that StockStar understands
//! its answers, by reading the list of shares and ten years of prices of
//! five large companies. This needs no account and stores nothing.
//!
//! With an Analytics Token of Upstox it also asks for the results of these
//! companies. It takes the token of the environment, the one that the dashboard
//! saved, or asks for one, and shows none of them. It puts each answer, just as
//! it came, into `target/upstox-answers`, to be compared with what the
//! companies have published. That folder is not part of the repository.
//!
//! Run it with `cargo run -p stockstar-sources --example zz_probe`.

use std::{
    error::Error,
    fs,
    io::{self, IsTerminal, Write},
    path::Path,
};

use jiff::{Timestamp, ToSpan};
use stockstar_core::to_india_time;
use stockstar_sources::upstox::{Exchange, Token, Upstox, UpstoxError};

/// Two ordinary companies, one with minority owners, a bank and a lender.
const COMPANIES: [(&str, &str); 5] = [
    ("TCS", "INE467B01029"),
    ("Reliance Industries", "INE002A01018"),
    ("Tata Steel", "INE081A01020"),
    ("HDFC Bank", "INE040A01034"),
    ("Bajaj Finance", "INE296A01032"),
];

/// The name of the file and the address of each kind of answer.
const ANSWERS: [(&str, &str); 9] = [
    (
        "income-group-years",
        "income-statement?type=consolidated&time_period=yearly&fs=true",
    ),
    (
        "income-group-quarters",
        "income-statement?type=consolidated&time_period=quarterly&fs=true",
    ),
    (
        "income-alone-years",
        "income-statement?type=standalone&time_period=yearly&fs=true",
    ),
    (
        "balance-group",
        "balance-sheet?type=consolidated&time_period=yearly&fs=true",
    ),
    (
        "balance-alone",
        "balance-sheet?type=standalone&time_period=yearly&fs=true",
    ),
    ("cash-group", "cash-flow?type=consolidated&fs=true"),
    ("profile", "profile"),
    ("ratios", "key-ratios"),
    ("actions", "corporate-actions"),
];

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let upstox = Upstox::new()?.with_token(token()?);
    // The results come first, so that a wrong token shows at once.
    if upstox.has_token() {
        save_results(&upstox).await?;
    }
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
    if !upstox.has_token() {
        println!("\nONLY PRICES were checked. There was no token, so NO RESULTS were saved.");
    } else {
        println!("\nThe prices were checked and the results are saved.");
    }
    Ok(())
}

/// The token of the user, or the one that is typed now.
fn token() -> io::Result<Option<Token>> {
    let token = Token::of_user();
    if token.is_some() || !io::stdin().is_terminal() {
        return Ok(token);
    }
    print!("Paste the Analytics Token of Upstox and press Enter: ");
    io::stdout().flush()?;
    let mut typed = String::new();
    io::stdin().read_line(&mut typed)?;
    Ok(Token::new(&typed))
}

async fn save_results(upstox: &Upstox) -> Result<(), Box<dyn Error>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/upstox-answers");
    upstox.try_token().await?;
    fs::create_dir_all(&folder)?;
    for (name, isin) in COMPANIES {
        for (kind, address) in ANSWERS {
            match upstox.about(isin, address).await {
                Ok(body) => {
                    fs::write(folder.join(format!("{name} {kind}.json")), &body)?;
                    println!("{name} {kind}: {} bytes", body.len());
                }
                Err(error @ UpstoxError::Refused { .. }) => println!("{name} {kind}: {error}"),
                Err(error) => return Err(error.into()),
            }
        }
    }
    println!("The answers are in {}", folder.display());
    Ok(())
}
