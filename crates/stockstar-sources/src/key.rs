//! The keys of the user to services that ask for one. A key is free, and it is
//! sent to its own service only.

use std::{
    env, fmt, fs,
    io::{self, Write},
    path::PathBuf,
};

/// Many times longer than a real one.
const LONGEST: usize = 8 * 1024;

/// A service that needs a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Service {
    TwelveData,
    Fincrux,
}

impl Service {
    pub const ALL: [Self; 2] = [Self::TwelveData, Self::Fincrux];

    pub const fn name(self) -> &'static str {
        match self {
            Self::TwelveData => "Twelve Data",
            Self::Fincrux => "Fincrux",
        }
    }

    /// Where the user gets a key.
    pub const fn page(self) -> &'static str {
        match self {
            Self::TwelveData => "https://twelvedata.com/register",
            Self::Fincrux => "https://fincrux.org",
        }
    }

    /// The variable that comes before the file, for scripts.
    pub const fn variable(self) -> &'static str {
        match self {
            Self::TwelveData => "STOCKSTAR_TWELVEDATA_KEY",
            Self::Fincrux => "STOCKSTAR_FINCRUX_KEY",
        }
    }

    const fn file_name(self) -> &'static str {
        match self {
            Self::TwelveData => "twelvedata-key",
            Self::Fincrux => "fincrux-key",
        }
    }
}

/// Whoever has it can use up the requests of the user. So no message shows it,
/// and nothing but its own file stores it.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(String);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(hidden)")
    }
}

impl Key {
    /// Gives nothing for a text that cannot be a key.
    pub fn new(raw: &str) -> Option<Self> {
        let text = raw.trim();
        let fits =
            (1..=LONGEST).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic());
        fits.then(|| Self(text.to_owned()))
    }

    /// The key of the environment or, without one, the saved key.
    pub fn of_user(service: Service) -> Option<Self> {
        Self::of_environment(service).or_else(|| KeyFile::of_user(service)?.read())
    }

    pub fn of_environment(service: Service) -> Option<Self> {
        Self::new(&env::var(service.variable()).ok()?)
    }

    pub(crate) fn text(&self) -> &str {
        &self.0
    }

    /// A text of the service without the key, should it be repeated there.
    pub(crate) fn hide_in(&self, text: &str) -> String {
        text.replace(&self.0, "(your key)")
    }
}

/// Where a key is kept. The folder belongs to the user and stays on this
/// computer.
pub struct KeyFile(PathBuf);

impl KeyFile {
    pub fn of_user(service: Service) -> Option<Self> {
        let dirs = directories::ProjectDirs::from("", "", "stockstar")?;
        Some(Self(dirs.data_local_dir().join(service.file_name())))
    }

    pub fn at(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn read(&self) -> Option<Key> {
        Key::new(&fs::read_to_string(&self.0).ok()?)
    }

    pub fn write(&self, key: &Key) -> io::Result<()> {
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder)?;
        }
        // An old file could have wider permissions, which a new one has not.
        self.remove()?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&self.0)?.write_all(key.text().as_bytes())
    }

    /// Forgets the key. It is no error when there is none.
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
    fn a_key_is_kept_and_never_shown() {
        let key = Key::new("  made.up-key_1\r\n").unwrap();
        assert_eq!(key.text(), "made.up-key_1");
        assert_eq!(format!("{key:?}"), "Key(hidden)");
        assert_eq!(key.hide_in("no made.up-key_1!"), "no (your key)!");
        for wrong in ["", "  ", "two words", "naïve", &"x".repeat(LONGEST + 1)] {
            assert_eq!(Key::new(wrong), None);
        }
        let folder = tempfile::tempdir().unwrap();
        let file = KeyFile::at(folder.path().join("new").join("key"));
        assert_eq!(file.read(), None);
        file.remove().unwrap();
        file.write(&key).unwrap();
        assert_eq!(file.read(), Some(key));
        let other = Key::new("another").unwrap();
        file.write(&other).unwrap();
        assert_eq!(file.read(), Some(other));
        file.remove().unwrap();
        assert_eq!(file.read(), None);
    }

    #[test]
    fn every_service_has_a_file_of_its_own() {
        let [one, two] = Service::ALL.map(|service| KeyFile::of_user(service).unwrap().0);
        assert_ne!(one, two);
        assert_eq!(one.parent(), two.parent());
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_read_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("key");
        fs::write(&path, "old").unwrap();
        let file = KeyFile::at(path.clone());
        file.write(&Key::new("new").unwrap()).unwrap();
        let mode = fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
