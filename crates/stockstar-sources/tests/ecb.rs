#![allow(clippy::unwrap_used)]

use stockstar_core::Currency;
use stockstar_sources::ecb::{Ecb, EcbError};

#[path = "support/fake_server.rs"]
mod fake_server;
use fake_server::FakeServer;

const RATES: &str = r#"<Envelope xmlns="http://www.gesmes.org/xml/2002-08-01"><Cube>
    <Cube time="2026-12-23"><Cube currency="USD" rate="1.25"/></Cube></Cube></Envelope>"#;

#[tokio::test]
async fn asks_the_bank_once_for_all_rates() {
    let server = FakeServer::start(|_| (200, RATES.into())).await;
    let fetch = Ecb::for_tests(&server.address)
        .unwrap()
        .rates()
        .await
        .unwrap();
    assert_eq!(fetch.rates[0].currency, Currency::USD);
    assert_eq!(fetch.sha256.len(), 64);
    assert_eq!(
        server.take_requests(),
        ["/stats/eurofxref/eurofxref-daily.xml"]
    );
}

#[tokio::test]
async fn an_answer_without_rates_is_an_error() {
    let server = FakeServer::start(|_| (404, Vec::new())).await;
    let error = Ecb::for_tests(&server.address).unwrap().rates().await;
    assert_eq!(error.unwrap_err(), EcbError::Refused(404));
}
