//! One adapter per data source. Each adapter turns a file or a response into
//! plain `stockstar-core` types; none of them writes to the store.

pub mod india;
pub mod kite;
mod local_file;
pub mod xbrl;

pub use local_file::{LocalFile, LocalFileError, MAX_FILE_BYTES};
