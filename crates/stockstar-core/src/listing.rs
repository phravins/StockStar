use crate::Isin;

/// A share that can be bought on NSE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub isin: Isin,
    pub symbol: String,
    pub name: String,
    /// Whether it trades on NSE Emerge, the market for small companies.
    pub small: bool,
    /// Whether BSE lists the same share, so that prices can be compared.
    pub on_bse: bool,
}
