//! Cross-check against the Python generator: on its fixture files, the Rust parsers must
//! reject exactly the lines listed in `malformed.csv`, and accept every other row.
//!
//! Fixtures: `uv run datagen --orders 600 --days 30 --seed 7 --malformed-rate 0.03
//!            --out services/recon-engine/tests/fixtures/small`

use std::collections::BTreeSet;
use std::path::PathBuf;

use recon_engine::ingest::{Parsed, RowError, bank, orders, settlements};

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/small")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

/// Line numbers `malformed.csv` lists for one file.
fn listed_malformed(file: &str) -> BTreeSet<u32> {
    let bytes = fixture("malformed.csv");
    let mut reader = csv::Reader::from_reader(bytes.as_slice());
    reader
        .records()
        .map(|r| r.unwrap())
        .filter(|r| &r[0] == file)
        .map(|r| r[1].parse().unwrap())
        .collect()
}

/// Data rows in a CSV file (lines minus the header).
fn data_rows(name: &str) -> usize {
    fixture(name).iter().filter(|&&b| b == b'\n').count() - 1
}

fn check<T>(name: &str, parsed: Parsed<T>) -> Vec<RowError> {
    let rejected: BTreeSet<u32> = parsed.errors.iter().map(|e| e.line_no).collect();
    let listed = listed_malformed(name);
    assert!(
        !listed.is_empty(),
        "fixture {name} should contain malformed rows"
    );
    assert_eq!(
        rejected, listed,
        "{name}: rejected lines differ from malformed.csv"
    );
    assert_eq!(parsed.total(), data_rows(name));
    assert_eq!(parsed.rows.len(), data_rows(name) - listed.len());
    parsed.errors
}

#[test]
fn orders_fixture() {
    let errors = check("orders.csv", orders::parse(&fixture("orders.csv")).unwrap());
    // Every error carries the original text, for the person fixing the file.
    assert!(errors.iter().all(|e| e.raw_line.starts_with("ORD-")));
}

#[test]
fn settlements_fixture() {
    check(
        "settlements.csv",
        settlements::parse(&fixture("settlements.csv")).unwrap(),
    );
}

#[test]
fn bank_fixture() {
    let bytes = fixture("bank.csv");
    let parsed = bank::parse(&bytes, "ACC-0001").unwrap();
    // Fingerprints of the accepted rows are unique: no false duplicates within a statement.
    let unique: BTreeSet<[u8; 32]> = parsed.rows.iter().map(|r| r.fingerprint).collect();
    assert_eq!(unique.len(), parsed.rows.len());
    check("bank.csv", parsed);
}
