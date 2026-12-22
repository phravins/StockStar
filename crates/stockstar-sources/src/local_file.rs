use std::{fs::File, io::Read, path::Path};

use sha2::{Digest, Sha256};
use stockstar_core::clean_text;
use thiserror::Error;

/// Larger than any results filing, small enough to hold in memory safely.
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;

/// A downloaded file, read once so that the hash always describes exactly the
/// bytes that were parsed.
#[derive(Debug, Clone)]
pub struct LocalFile {
    pub name: String,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

#[derive(Debug, Error)]
pub enum LocalFileError {
    #[error("cannot read the file: {0}")]
    Io(#[from] std::io::Error),
    #[error("this is not a regular file")]
    NotAFile,
    #[error("the file is larger than the {} MB limit", MAX_FILE_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("the file is empty")]
    Empty,
}

impl LocalFile {
    pub fn read(path: &Path) -> Result<Self, LocalFileError> {
        // Checked before opening, because opening a named pipe would block.
        if !path.metadata()?.is_file() {
            return Err(LocalFileError::NotAFile);
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(LocalFileError::TooLarge);
        }
        if bytes.is_empty() {
            return Err(LocalFileError::Empty);
        }
        let name = path.file_name().map(|n| clean_text(&n.to_string_lossy()));
        Ok(Self::from_bytes(name.unwrap_or_default(), bytes))
    }

    pub fn from_bytes(name: String, bytes: Vec<u8>) -> Self {
        let sha256 = sha256_hex(&bytes);
        Self {
            name,
            bytes,
            sha256,
        }
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_the_exact_bytes() {
        let file = LocalFile::from_bytes("a.xml".into(), b"abc".to_vec());
        // The SHA-256 test vector for "abc" from FIPS 180-2.
        assert_eq!(
            file.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn refuses_folders_empty_and_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            LocalFile::read(dir.path()),
            Err(LocalFileError::NotAFile)
        ));

        let empty = dir.path().join("empty.xml");
        File::create(&empty).unwrap();
        assert!(matches!(
            LocalFile::read(&empty),
            Err(LocalFileError::Empty)
        ));

        let big = dir.path().join("big.xml");
        File::create(&big)
            .unwrap()
            .set_len(MAX_FILE_BYTES + 1)
            .unwrap();
        assert!(matches!(
            LocalFile::read(&big),
            Err(LocalFileError::TooLarge)
        ));
    }
}
