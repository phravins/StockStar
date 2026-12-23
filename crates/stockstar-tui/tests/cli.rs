//! Runs the real program on made-up filings.
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use tempfile::TempDir;

const COMPANY: &str =
    include_str!("../../stockstar-sources/tests/fixtures/ind_as_consolidated_q4.xml");
const BANK: &str = include_str!("../../stockstar-sources/tests/fixtures/bank_standalone_q1.xml");
const PUBLISHED: &str = include_str!("../../../accuracy/example.toml");

struct Desk {
    dir: TempDir,
}

impl Desk {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn run(&self, args: &[&str], file: Option<&Path>) -> (bool, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_stockstar"))
            .env("STOCKSTAR_DB", self.dir.path().join("test.db"))
            .args(args)
            .args(file)
            .output()
            .unwrap();
        let text = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(text).unwrap())
    }
}

#[test]
fn import_show_and_verify() {
    let desk = Desk::new();
    let filing = desk.file("INDAS_1_25042025183000_WEB.xml", COMPANY);
    let (ok, text) = desk.run(&["import"], Some(&filing));
    assert!(ok, "{text}");
    assert!(text.contains("stored as version 1"), "{text}");

    let (ok, text) = desk.run(&["show", "exampleind"], None);
    assert!(ok, "{text}");
    let line = text.lines().find(|l| l.contains("4,567.00 cr")).unwrap();
    for part in [
        "Revenue from operations",
        "Ind AS",
        "filed 2025-04-25 v1",
        "INDAS_1_",
    ] {
        assert!(line.contains(part), "{line}");
    }

    let published = desk.file("good.toml", PUBLISHED);
    let (ok, text) = desk.run(&["verify"], Some(&published));
    assert!(ok && text.contains("1 of 1 companies match"), "{text}");
}

#[test]
fn verify_reports_wrong_and_missing_figures() {
    let desk = Desk::new();
    let filing = desk.file("INDAS_1_25042025183000_WEB.xml", COMPANY);
    desk.run(&["import"], Some(&filing));

    let wrong = desk.file("wrong.toml", &PUBLISHED.replace("4,567.00", "4,567.01"));
    let (ok, text) = desk.run(&["verify"], Some(&wrong));
    assert!(!ok && text.contains("DIFFERS, stored 4567"), "{text}");

    let missing = desk.file(
        "missing.toml",
        &PUBLISHED.replace("net_profit", "tax_expense"),
    );
    let (ok, text) = desk.run(&["verify"], Some(&missing));
    assert!(
        !ok && text.contains("MISSING") && text.contains("0 of 1"),
        "{text}"
    );
}

#[test]
fn import_asks_for_what_the_file_lacks() {
    let desk = Desk::new();
    let filing = desk.file("bank.xml", BANK);
    let (ok, text) = desk.run(&["import"], Some(&filing));
    assert!(!ok && text.contains("--isin"), "{text}");
    let (ok, text) = desk.run(&["import", "--isin", "INE0TESTB012"], Some(&filing));
    assert!(!ok && text.contains("--filed"), "{text}");
    let given = ["import", "--isin", "INE0TESTB012", "--filed", "2024-07-20"];
    let (ok, text) = desk.run(&given, Some(&filing));
    assert!(ok, "{text}");
    // A second import changes nothing, and says so.
    let (ok, text) = desk.run(&given, Some(&filing));
    assert!(ok && text.contains("already stored"), "{text}");
}

#[test]
fn one_bad_file_does_not_stop_the_others() {
    let desk = Desk::new();
    let bad = desk.file("bad.xml", "<!DOCTYPE x><x/>");
    let good = desk.file("INDAS_1_25042025183000_WEB.xml", COMPANY);
    let (ok, text) = desk.run(&["import", bad.to_str().unwrap()], Some(&good));
    assert!(!ok);
    assert!(
        text.contains("DOCTYPE") && text.contains("stored as version 1"),
        "{text}"
    );
}

#[test]
fn a_whole_folder_can_be_imported() {
    let desk = Desk::new();
    desk.file("INDAS_1_25042025183000_WEB.xml", COMPANY);
    desk.file("holiday.xml", "<photos/>");
    desk.file("notes.txt", "nothing");
    let folder = desk.dir.path().to_owned();
    let (ok, text) = desk.run(&["import"], Some(&folder));
    assert!(ok, "{text}");
    assert!(text.contains("2 XML files"), "{text}");
    assert!(
        text.contains("1 files imported, 0 were already stored, 1 are not results"),
        "{text}"
    );
    let (ok, text) = desk.run(&["import"], Some(&folder));
    assert!(
        ok && text.contains("0 files imported, 1 were already stored"),
        "{text}"
    );

    let (ok, text) = desk.run(&["results", "exampleind"], None);
    assert!(ok, "{text}");
    for part in [
        "stored   quarter to 31 March 2025, Consolidated, filed 2025-04-25",
        "MISSING  quarter to 31 March 2026",
        "corporate-integrated-filing?symbol=EXAMPLEIND",
    ] {
        assert!(text.contains(part), "{part} is not in\n{text}");
    }
}

#[test]
fn raw_inspection_works_on_files_that_cannot_be_imported() {
    let desk = Desk::new();
    let unknown = desk.file("x.xml", &COMPANY.replace("NatureOfReport", "KindOfReport"));
    let (ok, text) = desk.run(&["inspect"], Some(&unknown));
    assert!(!ok && text.contains("standalone or consolidated"), "{text}");
    let (ok, text) = desk.run(&["inspect", "--raw"], Some(&unknown));
    assert!(
        ok && text.contains("KindOfReportStandaloneConsolidated = Consolidated"),
        "{text}"
    );
    // Inspecting stores nothing.
    let (_, text) = desk.run(&["companies"], None);
    assert!(text.contains("No companies yet"), "{text}");
}

#[test]
fn rate_says_what_is_missing() {
    let desk = Desk::new();
    let (ok, text) = desk.run(&["rate"], None);
    assert!(ok && text.contains("No results are stored yet"), "{text}");
    let filing = desk.file("INDAS_1_25042025183000_WEB.xml", COMPANY);
    desk.run(&["import"], Some(&filing));
    let (ok, text) = desk.run(&["rate", "exampleind"], None);
    assert!(ok, "{text}");
    for part in ["No rating", "3 full years in a row", "No daily prices"] {
        assert!(text.contains(part), "{part} is not in\n{text}");
    }
    let (ok, text) = desk.run(&["rate"], None);
    assert!(ok && text.contains("no rating"), "{text}");
}

#[test]
fn export_writes_the_files_that_were_asked_for() {
    let desk = Desk::new();
    let filing = desk.file("INDAS_1_25042025183000_WEB.xml", COMPANY);
    desk.run(&["import"], Some(&filing));
    let folder = desk.dir.path().join("files/of today");
    let names = || {
        let mut names: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        // The day is that of the test.
        let cut = |name: &String| name.replace(char::is_numeric, "").replace("---", "-");
        names.iter().map(cut).collect::<Vec<_>>()
    };
    let export = ["export", "exampleind", "--offline", "--to"];
    let to = folder.to_str().unwrap();
    let (ok, text) = desk.run(&[&export[..], &[to, "--format", "pdf"]].concat(), None);
    assert!(ok, "{text}");
    assert_eq!(names(), ["EXAMPLEIND-.pdf"]);
    let (ok, text) = desk.run(&[&export[..], &[to]].concat(), None);
    assert!(ok && text.contains("Example Industries"), "{text}");
    assert_eq!(
        names(),
        [
            "EXAMPLEIND--rating.csv",
            "EXAMPLEIND--results.csv",
            "EXAMPLEIND-.pdf",
            "EXAMPLEIND-.xlsx"
        ]
    );
    let (ok, text) = desk.run(&["export", "UNKNOWN", "--offline", "--to", to], None);
    assert!(!ok && text.contains("is not stored"), "{text}");
}

#[test]
fn the_help_starts_with_the_logo() {
    let desk = Desk::new();
    let (ok, help) = desk.run(&["--help"], None);
    assert!(ok, "{help}");
    // Without a command there is the same help.
    let (ok, alone) = desk.run(&[], None);
    assert!(ok, "{alone}");
    assert_eq!(alone, help);
    let logo: Vec<&str> = help.lines().skip(1).take(7).collect();
    assert!(logo[1].starts_with("   ▄█████▄     ██"), "{help}");
    assert!(logo[6].ends_with("▄██▀▀   ▀▀██▄"), "{help}");
    // It fits into a window of the usual width.
    assert!(logo.iter().all(|line| line.chars().count() < 80), "{help}");
    assert!(help.contains("\nStock⭐ "), "{help}");
    // No colours, as this is not a terminal.
    assert!(!help.contains('\u{1b}'), "{help}");
}
