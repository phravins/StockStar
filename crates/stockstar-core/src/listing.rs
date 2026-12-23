use crate::{ShareId, filing::coded_enum};

coded_enum! {
    /// Where a share is traded.
    Venue, "exchange" {
        NseAndBse = "nse_bse", "NSE and BSE";
        Nse = "nse", "NSE";
        Bse = "bse", "BSE";
        Nasdaq = "nasdaq", "Nasdaq";
        Nyse = "nyse", "NYSE";
        NyseAmerican = "nyse_american", "NYSE American";
        NyseArca = "nyse_arca", "NYSE Arca";
        Cboe = "cboe", "Cboe";
        Texas = "texas", "Texas SE";
    }
}

impl Venue {
    pub const fn on_nse(self) -> bool {
        matches!(self, Self::Nse | Self::NseAndBse)
    }

    pub const fn on_bse(self) -> bool {
        matches!(self, Self::Bse | Self::NseAndBse)
    }
}

/// A share on the list of an exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub id: ShareId,
    pub symbol: String,
    pub name: String,
    pub venue: Venue,
    /// Whether it trades on the part of NSE or BSE for small companies.
    pub small: bool,
    /// The number that BSE gives the share.
    pub bse_code: Option<String>,
    /// The number that the company has at the SEC of the United States.
    pub cik: Option<u32>,
}

impl Listing {
    /// Where it is traded, in words.
    pub fn traded_on(&self) -> &'static str {
        match (self.venue, self.small) {
            (Venue::Nse, true) => "NSE Emerge",
            (Venue::Bse, true) => "BSE SME",
            (venue, _) => venue.label(),
        }
    }
}
