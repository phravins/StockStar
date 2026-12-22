//! Financial results that Indian listed companies file with the exchanges.

mod file_name;
mod results;
mod tags;

pub use results::{ImportError, ResultsFile, UnmappedFact};
pub use tags::ResultsForm;
