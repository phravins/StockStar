use stockstar_core::ShareId;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "the database was made by a newer StockStar (version {found}, this one knows {known}); \
         update the program"
    )]
    TooNew { found: u32, known: u32 },
    #[error(
        "{symbol} is already stored as {stored}, but you gave {given}. Check the ISIN; the file \
         does not state one itself"
    )]
    SymbolHasOtherIsin {
        symbol: String,
        stored: ShareId,
        given: ShareId,
    },
}
