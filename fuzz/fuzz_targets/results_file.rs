//! Feeds arbitrary bytes to the results importer. Any panic, hang or runaway
//! memory use is a bug, because downloaded files are untrusted.
#![no_main]

use libfuzzer_sys::fuzz_target;
use stockstar_sources::{
    LocalFile,
    india::{ResultsFile, ResultsForm},
};

fuzz_target!(|data: &[u8]| {
    let file = LocalFile::from_bytes("fuzz.xml".to_owned(), data.to_vec());
    if let Ok(results) = ResultsFile::parse(&file, None) {
        assert!(!results.company_name.chars().any(char::is_control));
    }
    let _ = ResultsFile::parse(&file, Some(ResultsForm::IndAs));
});
