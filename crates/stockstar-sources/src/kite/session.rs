use jiff::Timestamp;
use reqwest::Url;
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};
use stockstar_core::{from_india_time, to_india_time};
use thiserror::Error;

use crate::local_file::hex;

/// A login that can read prices until it ends.
#[derive(Debug, Clone)]
pub struct Session {
    pub api_key: String,
    pub access_token: SecretString,
    pub ends_at: Timestamp,
}

impl Session {
    pub fn has_ended(&self, now: Timestamp) -> bool {
        now >= self.ends_at
    }
}

/// The page on which you log in to Kite in a browser.
pub fn login_url(api_key: &str) -> String {
    format!("https://kite.zerodha.com/connect/login?v=3&api_key={api_key}")
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LoginError {
    #[error("Kite reports that the login did not succeed; start again")]
    NotSuccessful,
    #[error("there is no request token in that; paste the whole address from the browser")]
    NoToken,
}

/// Takes the one-time request token out of the address that Kite sends the
/// browser to after a login. The bare token is accepted too.
pub fn request_token_from(pasted: &str) -> Result<SecretString, LoginError> {
    let pasted = pasted.trim();
    let token = match Url::parse(pasted) {
        Ok(url) => {
            let value = |name| {
                url.query_pairs()
                    .find(|(key, _)| key == name)
                    .map(|(_, v)| v)
            };
            if value("status").is_some_and(|status| status != "success") {
                return Err(LoginError::NotSuccessful);
            }
            value("request_token").map(|token| token.into_owned())
        }
        Err(_) => Some(pasted.to_owned()),
    };
    let token = token.filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric()));
    token.map(SecretString::from).ok_or(LoginError::NoToken)
}

/// Proves to Kite that the login comes from the holder of the API secret.
pub(super) fn checksum(
    api_key: &str,
    request_token: &SecretString,
    api_secret: &SecretString,
) -> String {
    let mut hash = Sha256::new();
    hash.update(api_key);
    hash.update(request_token.expose_secret());
    hash.update(api_secret.expose_secret());
    hex(&hash.finalize())
}

/// Access tokens stop working at 6 in the morning, which is taken to be India
/// time. If that is wrong, Kite's own refusal still ends the session.
pub(super) fn end_of_session(login: Timestamp) -> Timestamp {
    let local = to_india_time(login);
    let today = local.date().at(6, 0, 0, 0);
    let next = match local < today {
        true => Some(today),
        false => local.date().tomorrow().ok().map(|day| day.at(6, 0, 0, 0)),
    };
    next.and_then(from_india_time).unwrap_or(login)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(pasted: &str) -> Result<String, LoginError> {
        request_token_from(pasted).map(|t| t.expose_secret().to_owned())
    }

    #[test]
    fn finds_the_request_token() {
        let address = "http://127.0.0.1/?action=login&status=success&request_token=Ab12";
        assert_eq!(token(address).as_deref(), Ok("Ab12"));
        assert_eq!(
            token(" https://x.example/kite?request_token=Ab12\n").as_deref(),
            Ok("Ab12")
        );
        assert_eq!(token("Ab12").as_deref(), Ok("Ab12"));
    }

    #[test]
    fn refuses_what_is_not_a_request_token() {
        assert_eq!(
            token("http://127.0.0.1/?status=cancelled"),
            Err(LoginError::NotSuccessful)
        );
        for bad in [
            "",
            "http://127.0.0.1/",
            "http://127.0.0.1/?request_token=",
            "a b",
            "a\u{1b}b",
        ] {
            assert_eq!(token(bad), Err(LoginError::NoToken), "{bad:?}");
        }
    }

    #[test]
    fn checksum_joins_the_three_parts() {
        // SHA-256 of "abc", the test vector from FIPS 180-2.
        assert_eq!(
            checksum("a", &"b".to_owned().into(), &"c".to_owned().into()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_session_ends_at_the_next_six_in_the_morning_in_india() {
        let end = |login: &str| end_of_session(login.parse().unwrap()).to_string();
        // 9:00 in India, so the end is 6:00 the next day, which is 0:30 UTC.
        assert_eq!(end("2026-12-22T03:30:00Z"), "2026-12-23T00:30:00Z");
        // 5:59 and 6:00 in India on the same day.
        assert_eq!(end("2026-12-22T00:29:00Z"), "2026-12-22T00:30:00Z");
        assert_eq!(end("2026-12-22T00:30:00Z"), "2026-12-23T00:30:00Z");
    }

    #[test]
    fn debug_output_hides_the_token() {
        let session = Session {
            api_key: "key".into(),
            access_token: "very-secret".to_owned().into(),
            ends_at: Timestamp::UNIX_EPOCH,
        };
        assert!(!format!("{session:?}").contains("very-secret"));
    }
}
