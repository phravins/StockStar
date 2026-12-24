//! The reference rates of the European Central Bank, which it publishes on every
//! working day at about 16:00 in Frankfurt. The service needs no account.

use std::{num::NonZeroU32, time::Duration};

use jiff::Timestamp;
use reqwest::Url;
use rust_decimal::Decimal;
use stockstar_core::{Currency, EuroRate, RateFetch, parse_date};
use thiserror::Error;

use crate::{
    http::{Http, HttpError, Pace, USUAL_TRIES},
    local_file::sha256_hex,
    xbrl::{Node, visit_children},
};

const HOME: &str = "https://www.ecb.europa.eu";
const DAILY: &str = "/stats/eurofxref/eurofxref-daily.xml";
/// The outer element of the file.
const ENVELOPE: (&str, &str) = ("http://www.gesmes.org/xml/2002-08-01", "Envelope");
/// Many times larger than some thirty rates.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EcbError {
    #[error("the European Central Bank refused the request (HTTP {0})")]
    Refused(u16),
    #[error("the European Central Bank is not available now (HTTP {0}); try again later")]
    Unavailable(u16),
    #[error("cannot reach the European Central Bank: {0}")]
    Network(String),
    #[error("the European Central Bank sent rates that do not make sense: {0}")]
    BadResponse(String),
}

impl From<HttpError> for EcbError {
    fn from(error: HttpError) -> Self {
        match error {
            HttpError::Unavailable(status) => Self::Unavailable(status),
            HttpError::Network(reason) => Self::Network(reason),
            HttpError::TooLarge => bad("they are too large"),
        }
    }
}

fn bad(reason: &str) -> EcbError {
    EcbError::BadResponse(reason.to_owned())
}

pub struct Ecb {
    http: Http,
    page: Url,
}

impl Ecb {
    pub fn new() -> Result<Self, EcbError> {
        let pace = Pace {
            gap: Duration::from_secs(1),
            at_once: NonZeroU32::MIN,
            timeout: Duration::from_secs(30),
            first_wait: Duration::from_secs(1),
            tries: USUAL_TRIES,
            limit_is_an_answer: false,
        };
        Self::connect(HOME, &pace)
    }

    /// Talks to a stand-in for the bank on this computer, for tests.
    pub fn for_tests(base: &str) -> Result<Self, EcbError> {
        Self::connect(base, &Pace::for_tests(Duration::from_millis(1)))
    }

    fn connect(base: &str, pace: &Pace) -> Result<Self, EcbError> {
        let page = Url::parse(base).and_then(|base| base.join(DAILY));
        let page = page.map_err(|e| EcbError::Network(e.to_string()))?;
        let http = Http::new(&page, pace)?;
        Ok(Self { http, page })
    }

    /// The rates of the last working day.
    pub async fn rates(&self) -> Result<RateFetch, EcbError> {
        let (status, body) = self.http.get(self.page.clone(), MAX_RESPONSE_BYTES).await?;
        if !status.is_success() {
            return Err(EcbError::Refused(status.as_u16()));
        }
        Ok(RateFetch {
            rates: read(&body)?,
            sha256: sha256_hex(&body),
            fetched_at: Timestamp::now(),
        })
    }
}

fn read(bytes: &[u8]) -> Result<Vec<EuroRate>, EcbError> {
    let mut rates = Vec::new();
    let mut trouble = None;
    visit_children(bytes, ENVELOPE, |node| {
        for day in node.children.iter().filter(|_| node.name == "Cube") {
            match read_day(day) {
                Ok(found) => rates.extend(found),
                Err(error) => trouble = Some(error),
            }
        }
        Ok(())
    })
    .map_err(|_| bad("they are not in the usual form"))?;
    if let Some(error) = trouble {
        return Err(error);
    }
    if !rates.iter().any(|rate| rate.currency == Currency::USD) {
        return Err(bad("the one of the dollar is missing"));
    }
    Ok(rates)
}

fn read_day(node: &Node) -> Result<Vec<EuroRate>, EcbError> {
    let day = node.attribute("time").and_then(parse_date);
    let day = day.ok_or_else(|| bad("they have no day"))?;
    let rate = |node: &Node| {
        let currency = node.attribute("currency")?.parse().ok()?;
        let per_euro = Decimal::from_str_exact(node.attribute("rate")?).ok()?;
        (per_euro > Decimal::ZERO).then_some(EuroRate {
            currency,
            per_euro,
            day,
        })
    };
    let rates = node.children.iter().map(rate).collect::<Option<Vec<_>>>();
    let mut rates = rates.ok_or_else(|| bad("one of them is not a number"))?;
    // The euro itself, so that every currency is found in one way.
    let euro = Currency::EUR;
    rates.push(EuroRate {
        currency: euro,
        per_euro: Decimal::ONE,
        day,
    });
    Ok(rates)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gesmes:Envelope xmlns:gesmes="http://www.gesmes.org/xml/2002-08-01" xmlns="http://www.ecb.int/vocabulary/2002-08-01/eurofxref">
 <gesmes:subject>Reference rates</gesmes:subject>
 <gesmes:Sender><gesmes:name>European Central Bank</gesmes:name></gesmes:Sender>
 <Cube><Cube time='2026-12-23'><Cube currency='USD' rate='1.25'/><Cube currency='JPY' rate='200.5'/></Cube></Cube>
</gesmes:Envelope>"#;

    #[test]
    fn reads_the_rates_of_a_day() {
        let rates = read(RATES.as_bytes()).unwrap();
        let text: Vec<_> = rates
            .iter()
            .map(|rate| format!("{} {} {}", rate.day, rate.currency, rate.per_euro))
            .collect();
        assert_eq!(
            text,
            [
                "2026-12-23 USD 1.25",
                "2026-12-23 JPY 200.5",
                "2026-12-23 EUR 1"
            ]
        );
    }

    #[test]
    fn broken_rates_are_refused() {
        for (old, new) in [
            ("200.5", "0"),
            ("200.5", "-3"),
            ("200.5", "many"),
            ("2026-12-23", "2026-13-23"),
            ("USD", "CHF"),
            ("Envelope>", "Other>"),
        ] {
            let broken = RATES.replace(old, new);
            assert!(read(broken.as_bytes()).is_err(), "{old} {new}");
        }
        assert!(read(b"<html>").is_err());
        assert!(read(b"").is_err());
    }
}
