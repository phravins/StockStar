//! Keeps the Kite credentials in the operating system's keyring. They are never
//! written to the database, to a file or to the screen.

use anyhow::{Context, Result, anyhow};
use keyring::{Entry, Error};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use stockstar_sources::kite::Session;

const API_KEY: &str = "kite-api-key";
const API_SECRET: &str = "kite-api-secret";
const SESSION: &str = "kite-session";

/// Somewhere to keep named secrets. Tests use memory in place of the keyring.
pub trait SecretStore {
    fn get(&self, name: &str) -> Result<Option<SecretString>>;
    fn set(&self, name: &str, value: &SecretString) -> Result<()>;
    fn delete(&self, name: &str) -> Result<()>;
}

/// The operating system's keyring, with the name under which it files our
/// secrets.
pub struct Keyring(&'static str);

impl Keyring {
    pub fn new() -> Self {
        Self("stockstar")
    }
}

impl SecretStore for Keyring {
    fn get(&self, name: &str) -> Result<Option<SecretString>> {
        match Entry::new(self.0, name).and_then(|entry| entry.get_password()) {
            Ok(value) => Ok(Some(value.into())),
            Err(Error::NoEntry) => Ok(None),
            Err(error) => Err(explain(&error)),
        }
    }

    fn set(&self, name: &str, value: &SecretString) -> Result<()> {
        let entry = Entry::new(self.0, name).map_err(|e| explain(&e))?;
        entry
            .set_password(value.expose_secret())
            .map_err(|e| explain(&e))
    }

    fn delete(&self, name: &str) -> Result<()> {
        match Entry::new(self.0, name).and_then(|entry| entry.delete_credential()) {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(explain(&error)),
        }
    }
}

/// Some keyring errors carry the stored bytes, so those are not passed on.
fn explain(error: &Error) -> anyhow::Error {
    match error {
        Error::BadEncoding(_) | Error::BadDataFormat(..) => {
            anyhow!("the system keyring holds something that StockStar did not write")
        }
        Error::NoDefaultStore => {
            let reason = Entry::store_status()
                .as_ref()
                .err()
                .map(|e| format!(": {e}"));
            anyhow!(
                "no system keyring is running{}\nOn Linux, start one such as GNOME Keyring, \
                 KWallet or KeePassXC. StockStar does not keep secrets anywhere else.",
                reason.unwrap_or_default()
            )
        }
        other => anyhow!("cannot use the system keyring: {other}"),
    }
}

/// The identity of your Kite Connect app.
pub struct App {
    pub api_key: String,
    pub api_secret: SecretString,
}

#[derive(Serialize, Deserialize)]
struct SavedSession {
    api_key: String,
    access_token: String,
    ends_at: String,
}

pub struct Vault<S>(pub S);

impl<S: SecretStore> Vault<S> {
    pub fn app(&self) -> Result<Option<App>> {
        let (Some(api_key), Some(api_secret)) = (self.0.get(API_KEY)?, self.0.get(API_SECRET)?)
        else {
            return Ok(None);
        };
        Ok(Some(App {
            api_key: api_key.expose_secret().to_owned(),
            api_secret,
        }))
    }

    pub fn save_app(&self, app: &App) -> Result<()> {
        self.0.set(API_KEY, &app.api_key.clone().into())?;
        self.0.set(API_SECRET, &app.api_secret)
    }

    pub fn session(&self) -> Result<Option<Session>> {
        let Some(saved) = self.0.get(SESSION)? else {
            return Ok(None);
        };
        // The cause is left out, because it could quote the token.
        let unreadable = "the saved login cannot be read; run `stockstar login`";
        let saved: SavedSession =
            serde_json::from_str(saved.expose_secret()).map_err(|_| anyhow!(unreadable))?;
        Ok(Some(Session {
            api_key: saved.api_key,
            access_token: saved.access_token.into(),
            ends_at: saved.ends_at.parse().map_err(|_| anyhow!(unreadable))?,
        }))
    }

    pub fn save_session(&self, session: &Session) -> Result<()> {
        let saved = SavedSession {
            api_key: session.api_key.clone(),
            access_token: session.access_token.expose_secret().to_owned(),
            ends_at: session.ends_at.to_string(),
        };
        let text = serde_json::to_string(&saved).context("cannot save the login")?;
        self.0.set(SESSION, &text.into())
    }

    pub fn forget_session(&self) -> Result<()> {
        self.0.delete(SESSION)
    }

    pub fn forget_app(&self) -> Result<()> {
        self.0.delete(API_KEY)?;
        self.0.delete(API_SECRET)
    }
}

#[cfg(test)]
pub mod memory {
    use std::{cell::RefCell, collections::HashMap};

    use super::*;

    #[derive(Default)]
    pub struct Memory(pub RefCell<HashMap<String, String>>);

    impl SecretStore for Memory {
        fn get(&self, name: &str) -> Result<Option<SecretString>> {
            Ok(self.0.borrow().get(name).cloned().map(SecretString::from))
        }

        fn set(&self, name: &str, value: &SecretString) -> Result<()> {
            self.0
                .borrow_mut()
                .insert(name.to_owned(), value.expose_secret().to_owned());
            Ok(())
        }

        fn delete(&self, name: &str) -> Result<()> {
            self.0.borrow_mut().remove(name);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run with `cargo test -- --ignored` on a computer with a keyring. It
    /// uses a name of its own, so a real login is not touched. It is async like
    /// the commands, because a keyring that blocks could fail there.
    #[tokio::test]
    #[ignore = "needs a running system keyring"]
    async fn the_system_keyring_keeps_and_forgets_secrets() {
        let vault = Vault(Keyring("stockstar-test"));
        vault.forget_session().unwrap();
        vault.forget_app().unwrap();
        assert!(vault.app().unwrap().is_none() && vault.session().unwrap().is_none());

        let ends_at = "2026-12-23T00:30:00Z".parse().unwrap();
        let secret = |text: &str| SecretString::from(text.to_owned());
        vault
            .save_app(&App {
                api_key: "key".into(),
                api_secret: secret("shh"),
            })
            .unwrap();
        let session = Session {
            api_key: "key".into(),
            access_token: secret("tok"),
            ends_at,
        };
        vault.save_session(&session).unwrap();

        // A second handle, as in the next run of the program.
        let vault = Vault(Keyring("stockstar-test"));
        assert_eq!(
            vault.app().unwrap().unwrap().api_secret.expose_secret(),
            "shh"
        );
        let session = vault.session().unwrap().unwrap();
        assert_eq!(
            (session.access_token.expose_secret(), session.ends_at),
            ("tok", ends_at)
        );

        vault.forget_session().unwrap();
        vault.forget_app().unwrap();
        assert!(vault.app().unwrap().is_none() && vault.session().unwrap().is_none());
    }
}
