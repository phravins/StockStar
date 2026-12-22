//! Checks that this computer can reach Kite, by reading its public list of NSE
//! shares. It needs no account and stores nothing.
//!
//! Run it with `cargo run -p stockstar-sources --example zz_probe`.

use jiff::Timestamp;
use stockstar_sources::kite::{Kite, KiteError, Session};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), KiteError> {
    // The list is public, so these are placeholders and not a real login.
    let session = Session {
        api_key: "none".to_owned(),
        access_token: "none".to_owned().into(),
        ends_at: Timestamp::MAX,
    };
    let shares = Kite::new()?.shares(&session).await?;
    println!("Kite lists {} NSE shares and bonds.", shares.len());
    Ok(())
}
