use std::io::{self, Write};

use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use secrecy::SecretString;
use stockstar_core::to_india_time;
use stockstar_sources::kite::{Kite, login_url, request_token_from};

use crate::{
    Outcome,
    vault::{App, SecretStore, Vault},
};

/// Asks the user for something.
pub trait Prompt {
    fn line(&mut self, question: &str) -> Result<String>;
    /// Like `line`, but does not show what is typed.
    fn secret(&mut self, question: &str) -> Result<SecretString>;
}

pub struct Terminal;

impl Prompt for Terminal {
    fn line(&mut self, question: &str) -> Result<String> {
        eprint!("{question}");
        io::stderr().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        Ok(answer.trim().to_owned())
    }

    fn secret(&mut self, question: &str) -> Result<SecretString> {
        let answer = rpassword::prompt_password(question).context("cannot read the secret")?;
        Ok(answer.trim().to_owned().into())
    }
}

pub async fn login<S: SecretStore>(
    vault: &Vault<S>,
    prompt: &mut impl Prompt,
    kite: &Kite,
    out: &mut impl Write,
) -> Result<Outcome> {
    let saved = vault.app()?;
    let is_new = saved.is_none();
    let app = match saved {
        Some(app) => app,
        None => ask_for_app(prompt, out)?,
    };

    writeln!(out, "Open this page in your browser and log in:\n")?;
    writeln!(out, "  {}\n", login_url(&app.api_key))?;
    writeln!(
        out,
        "Your browser then goes to the redirect address of your Kite app. The page may"
    )?;
    writeln!(
        out,
        "fail to load, which is fine. Copy its whole address within a few minutes.\n"
    )?;
    out.flush()?;
    let request_token = request_token_from(&prompt.line("Address: ")?)?;
    let session = kite
        .log_in(
            &app.api_key,
            &app.api_secret,
            &request_token,
            Timestamp::now(),
        )
        .await?;

    // Saved only now, so that a mistyped key or secret is asked for again.
    if is_new {
        vault.save_app(&app)?;
    }
    vault.save_session(&session)?;
    let end = to_india_time(session.ends_at)
        .strftime("%H:%M on %-d %b %Y")
        .to_string();
    writeln!(out, "Logged in until {end}, India time.")?;
    Ok(Outcome::Good)
}

fn ask_for_app(prompt: &mut impl Prompt, out: &mut impl Write) -> Result<App> {
    writeln!(
        out,
        "Enter the API key and secret of your app from developers.kite.trade."
    )?;
    writeln!(out, "They are kept in your system keyring.\n")?;
    out.flush()?;
    let api_key = prompt.line("API key: ")?;
    ensure!(
        !api_key.is_empty() && api_key.bytes().all(|b| b.is_ascii_alphanumeric()),
        "an API key has only letters and digits"
    );
    Ok(App {
        api_key,
        api_secret: prompt.secret("API secret: ")?,
    })
}

pub async fn logout<S: SecretStore>(
    vault: &Vault<S>,
    kite: &Kite,
    forget_app: bool,
    out: &mut impl Write,
) -> Result<Outcome> {
    // A damaged login must still be removable.
    let session = vault.session().ok().flatten();
    vault.forget_session()?;
    if forget_app {
        vault.forget_app()?;
        writeln!(out, "Removed the API key and secret from your keyring.")?;
    }
    let Some(session) = session.filter(|s| !s.has_ended(Timestamp::now())) else {
        writeln!(out, "There is no active login.")?;
        return Ok(Outcome::Good);
    };
    if let Err(error) = kite.log_out(&session).await {
        writeln!(
            out,
            "Removed the login from your keyring, but Kite did not end it: {error}"
        )?;
        writeln!(out, "It ends by itself at 6 in the morning, India time.")?;
        return Ok(Outcome::Problems);
    }
    writeln!(out, "Logged out.")?;
    Ok(Outcome::Good)
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use super::*;
    use crate::{fake_kite::FakeKite, vault::memory::Memory};

    struct Script(Vec<&'static str>);

    impl Prompt for Script {
        fn line(&mut self, _: &str) -> Result<String> {
            Ok(self.0.remove(0).to_owned())
        }

        fn secret(&mut self, _: &str) -> Result<SecretString> {
            Ok(self.0.remove(0).to_owned().into())
        }
    }

    const ADDRESS: &str = "http://127.0.0.1/?status=success&request_token=once";

    async fn kite(accept: bool) -> (FakeKite, Kite) {
        let fake = FakeKite::start(move |_| match accept {
            true => (
                200,
                r#"{"status":"success","data":{"access_token":"daytoken"}}"#.into(),
            ),
            false => (
                403,
                r#"{"message":"no","error_type":"TokenException"}"#.into(),
            ),
        })
        .await;
        let kite = Kite::for_tests(&fake.address).unwrap();
        (fake, kite)
    }

    #[tokio::test]
    async fn asks_for_the_app_once_and_never_prints_secrets() {
        let (_fake, kite) = kite(true).await;
        let vault = Vault(Memory::default());
        let mut out = Vec::new();
        let mut script = Script(vec!["mykey", "mysecret", ADDRESS]);
        login(&vault, &mut script, &kite, &mut out).await.unwrap();
        // The second login needs the address only.
        login(&vault, &mut Script(vec![ADDRESS]), &kite, &mut out)
            .await
            .unwrap();

        let session = vault.session().unwrap().unwrap();
        assert_eq!(session.access_token.expose_secret(), "daytoken");
        assert!(!session.has_ended(Timestamp::now()));
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("api_key=mykey") && text.contains("06:00 on"),
            "{text}"
        );
        assert!(
            !text.contains("mysecret") && !text.contains("daytoken"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn a_failed_login_saves_nothing() {
        let (_fake, kite) = kite(false).await;
        let vault = Vault(Memory::default());
        let mut script = Script(vec!["mykey", "wrong", ADDRESS]);
        assert!(
            login(&vault, &mut script, &kite, &mut Vec::new())
                .await
                .is_err()
        );
        assert!(vault.0.0.borrow().is_empty());
    }

    #[tokio::test]
    async fn logout_ends_the_login_and_can_forget_the_app() {
        let (fake, kite) = kite(true).await;
        let vault = Vault(Memory::default());
        let mut script = Script(vec!["mykey", "mysecret", ADDRESS]);
        login(&vault, &mut script, &kite, &mut Vec::new())
            .await
            .unwrap();
        fake.take_requests();

        logout(&vault, &kite, false, &mut Vec::new()).await.unwrap();
        let [request] = &fake.take_requests()[..] else {
            panic!("one request expected")
        };
        assert_eq!(
            (&*request.method, &*request.path),
            ("DELETE", "/session/token")
        );
        assert!(vault.session().unwrap().is_none() && vault.app().unwrap().is_some());

        logout(&vault, &kite, true, &mut Vec::new()).await.unwrap();
        assert!(fake.take_requests().is_empty());
        assert!(vault.0.0.borrow().is_empty());
    }
}
