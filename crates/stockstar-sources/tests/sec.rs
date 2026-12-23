#![allow(clippy::unwrap_used)]

use stockstar_core::{EntityKind, Listing, ShareId, SourceKind, Venue};
use stockstar_sources::sec::{Filed, Sec, SecError};

#[path = "support/fake_server.rs"]
mod fake_server;
use fake_server::FakeServer;

const FACTS: &str = include_str!("fixtures/sec_company_facts.json");

fn share(symbol: &str) -> Listing {
    Listing {
        id: ShareId::us(symbol).unwrap(),
        symbol: symbol.into(),
        name: "Example Inc.".into(),
        venue: Venue::Nasdaq,
        small: false,
        bse_code: None,
        cik: Some(1),
    }
}

async fn server(tickers: &'static str, facts: Option<&'static str>) -> FakeServer {
    FakeServer::start(move |path| {
        if path == "/submissions/CIK0000000001.json" {
            let recent = r#"{"form":["6-K","20-F","10-Q","10-K"],
                "filingDate":["2026-11-02","2026-06-10","2026-05-01","2025-10-31"],
                "reportDate":["2026-09-30","2026-03-31","2025-12-27","2025-09-27"]}"#;
            let about = format!(
                r#"{{"name":"EXAMPLE INC","sic":"6021","tickers":{tickers},"filings":{{"recent":{recent}}}}}"#
            );
            (200, about.into())
        } else if path == "/api/xbrl/companyfacts/CIK0000000001.json" {
            facts.map_or((404, Vec::new()), |facts| (200, facts.into()))
        } else {
            (403, Vec::new())
        }
    })
    .await
}

#[tokio::test]
async fn gets_the_filings_of_a_company() {
    let server = server(r#"["EXMPL-B","EXMPL"]"#, Some(FACTS)).await;
    let sec = Sec::for_tests(&server.address).unwrap();
    for symbol in ["EXMPL", "EXMPL.B"] {
        let Filed { filings, newer } = sec.filings(&share(symbol)).await.unwrap();
        let newer = newer.unwrap();
        assert_eq!(
            newer.to_string(),
            "newer results to 2026-03-31, filed 2026-06-10 as form 20-F, are at the SEC, but its \
             open data does not have their figures yet"
        );
        assert_eq!(filings.len(), 2);
        let filing = &filings[0];
        assert_eq!(filing.share, ShareId::us(symbol).unwrap());
        assert_eq!(filing.entity_kind, EntityKind::Bank);
        assert_eq!(filing.source.kind, SourceKind::SecEdgar);
        assert_eq!(filing.source.file_name, "CIK0000000001.json");
        assert_eq!(filing.source.byte_len, FACTS.len() as u64);
    }
}

/// A symbol can pass to another company, whose results must not be shown.
#[tokio::test]
async fn a_symbol_must_still_belong_to_the_company() {
    let server = server(r#"["OTHER"]"#, Some(FACTS)).await;
    let sec = Sec::for_tests(&server.address).unwrap();
    let error = sec.filings(&share("EXMPL")).await.unwrap_err();
    assert!(matches!(error, SecError::OtherSymbol { .. }), "{error}");
    assert_eq!(server.take_requests().len(), 1);
}

#[tokio::test]
async fn missing_results_are_named() {
    let server = server(r#"["EXMPL"]"#, None).await;
    let sec = Sec::for_tests(&server.address).unwrap();
    let error = sec.filings(&share("EXMPL")).await.unwrap_err();
    assert_eq!(error, SecError::NoResults);
    let mut unknown = share("EXMPL");
    unknown.cik = None;
    let error = sec.filings(&unknown).await.unwrap_err();
    assert_eq!(error, SecError::UnknownCompany);
    unknown.cik = Some(2);
    let error = sec.filings(&unknown).await.unwrap_err();
    assert_eq!(error, SecError::Refused(403));
}
