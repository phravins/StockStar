//! The key to the results at Upstox: an Analytics Token, which only reads and
//! is valid for a year. Prices need none.

use std::{
    env, fmt, fs,
    io::{self, Write},
    path::PathBuf,
};

/// Comes before the file, for scripts.
const VARIABLE: &str = "STOCKSTAR_UPSTOX_TOKEN";

/// Many times longer than a real one.
const LONGEST: usize = 8 * 1024;

/// Whoever has it can read data in the name of the user. So no message shows
/// it, and nothing but its own file stores it.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(hidden)")
    }
}

impl Token {
    /// Gives nothing for a text that cannot be a token.
    pub fn new(raw: &str) -> Option<Self> {
        let text = raw.trim();
        let fits =
            (1..=LONGEST).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic());
        fits.then(|| Self(text.to_owned()))
    }

    /// The token of the environment or, without one, the saved token.
    pub fn of_user() -> Option<Self> {
        Self::of_environment().or_else(|| TokenFile::of_user()?.read())
    }

    pub fn of_environment() -> Option<Self> {
        Self::new(&env::var(VARIABLE).ok()?)
    }

    pub(crate) fn text(&self) -> &str {
        &self.0
    }
}

/// Where the token is kept. The folder belongs to the user and stays on this
/// computer.
pub struct TokenFile(PathBuf);

impl TokenFile {
    pub fn of_user() -> Option<Self> {
        let dirs = directories::ProjectDirs::from("", "", "stockstar")?;
        Some(Self(dirs.data_local_dir().join("upstox-token")))
    }

    pub fn at(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn read(&self) -> Option<Token> {
        Token::new(&fs::read_to_string(&self.0).ok()?)
    }

    pub fn write(&self, token: &Token) -> io::Result<()> {
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder)?;
        }
        // An old file could have wider permissions, which a new one has not.
        self.remove()?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&self.0)?.write_all(token.text().as_bytes())
    }

    /// Forgets the token. It is no error when there is none.
    pub fn remove(&self) -> io::Result<()> {
        match fs::remove_file(&self.0) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_kept_and_never_shown() {
        let token = Token::new("  made.up-token_1\r\n").unwrap();
        assert_eq!(token.text(), "made.up-token_1");
        assert_eq!(format!("{token:?}"), "Token(hidden)");
        for wrong in ["", "  ", "two words", "naïve", &"x".repeat(LONGEST + 1)] {
            assert_eq!(Token::new(wrong), None);
        }
        let folder = tempfile::tempdir().unwrap();
        let file = TokenFile::at(folder.path().join("new").join("token"));
        assert_eq!(file.read(), None);
        file.remove().unwrap();
        file.write(&token).unwrap();
        assert_eq!(file.read(), Some(token));
        let other = Token::new("another").unwrap();
        file.write(&other).unwrap();
        assert_eq!(file.read(), Some(other));
        file.remove().unwrap();
        assert_eq!(file.read(), None);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_read_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("token");
        fs::write(&path, "old").unwrap();
        let file = TokenFile::at(path.clone());
        file.write(&Token::new("new").unwrap()).unwrap();
        let mode = fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
