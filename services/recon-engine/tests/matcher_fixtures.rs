//! The matcher against the generator's answer key, without a database: parse the committed
//! fixtures with the import parsers, reconcile in memory, and compare the exceptions with
//! `ground_truth.csv`. Every injected anomaly must be found with the right ₹ amount, and
//! nothing else may be raised.
//!
//! Fixtures: `uv run datagen --orders 600 --days 30 --seed 7 --malformed-rate 0.03
//!            --out services/recon-engine/tests/fixtures/small`

use std::collections::BTreeSet;
use std::path::PathBuf;

use recon_engine::ingest::{bank, orders, settlements};
use recon_engine::recon::model::{
    BankRow, Exception, ExceptionKind, Input, Order, SettlementLine, TxnType,
};
use recon_engine::recon::reconcile;
use recon_engine::recon::rules::Tolerances;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/small")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

/// The input the database would hand the matcher after importing the fixtures; ids are
/// row positions.
fn fixture_input() -> Input {
    let orders = orders::parse(&fixture("orders.csv"))
        .unwrap()
        .rows
        .into_iter()
        .enumerate()
        .map(|(i, o)| Order {
            id: i as i64 + 1,
            order_id: o.order_id,
            business_date: o.business_date,
            amount_paise: o.amount_paise,
            payment_method: o.payment_method,
            payment_id: o.payment_id,
            refunded_paise: o.refunded_paise,
        })
        .collect();
    let lines = settlements::parse(&fixture("settlements.csv"))
        .unwrap()
        .rows
        .into_iter()
        .enumerate()
        .map(|(i, s)| SettlementLine {
            id: i as i64 + 1,
            txn_id: s.txn_id,
            txn_type: if s.txn_type == "payment" {
                TxnType::Payment
            } else {
                TxnType::Refund
            },
            payment_id: s.payment_id,
            order_ref: s.order_ref,
            settlement_id: s.settlement_id,
            settlement_utr: s.settlement_utr,
            settled_on: s.settled_on,
            txn_at: s.txn_at,
            method: s.method,
            gross_paise: s.gross_paise,
            fee_paise: s.fee_paise,
            gst_paise: s.gst_paise,
            net_paise: s.net_paise,
        })
        .collect();
    let bank_rows: Vec<BankRow> = bank::parse(&fixture("bank.csv"), "ACC-0001")
        .unwrap()
        .rows
        .into_iter()
        .enumerate()
        .map(|(i, b)| BankRow {
            id: i as i64 + 1,
            value_date: b.value_date,
            narration: b.narration,
            ref_no: b.ref_no,
            amount_paise: b.credit_paise - b.debit_paise,
            fingerprint: b.fingerprint,
        })
        .collect();
    let as_of = bank_rows.iter().map(|b| b.value_date).max().unwrap();
    Input {
        as_of,
        orders,
        lines,
        bank_rows,
    }
}

/// (anomaly type, the reference that identifies it, delta in paise). The identifying
/// reference per type is the same one `tools/eval` uses.
type Finding = (String, String, i64);

fn identity(kind: &str, payment_id: &str, txn_id: &str, settlement_id: &str, bank: &str) -> String {
    match kind {
        "duplicate_refund" => txn_id.to_owned(),
        "batch_mismatch" => settlement_id.to_owned(),
        "orphan_bank_credit" => bank.to_owned(),
        _ => payment_id.to_owned(),
    }
}

fn expected() -> BTreeSet<Finding> {
    let bytes = fixture("ground_truth.csv");
    let mut reader = csv::Reader::from_reader(bytes.as_slice());
    reader
        .records()
        .map(|r| {
            let r = r.unwrap();
            let delta: i64 = r[8].parse().unwrap();
            // Orphans have no id of their own: identify them by date, amount and reference.
            let bank = format!("{}|{}|{}", &r[7], delta, &r[6]);
            (
                r[1].to_owned(),
                identity(&r[1], &r[3], &r[4], &r[5], &bank),
                delta,
            )
        })
        .collect()
}

fn found(exceptions: &[Exception]) -> BTreeSet<Finding> {
    exceptions
        .iter()
        .map(|e| {
            let opt = |s: &Option<String>| s.clone().unwrap_or_default();
            let bank = format!(
                "{}|{}|{}",
                e.bank_date.map(|d| d.to_string()).unwrap_or_default(),
                e.delta_paise,
                opt(&e.bank_ref)
            );
            let kind = e.kind.as_str();
            (
                kind.to_owned(),
                identity(
                    kind,
                    &opt(&e.payment_id),
                    &opt(&e.txn_id),
                    &opt(&e.settlement_id),
                    &bank,
                ),
                e.delta_paise,
            )
        })
        .collect()
}

#[test]
fn finds_exactly_the_injected_anomalies() {
    let input = fixture_input();
    let out = reconcile(&input, &Tolerances::default());

    let expected = expected();
    let found = found(&out.exceptions);
    let missed: Vec<_> = expected.difference(&found).collect();
    let extra: Vec<_> = found.difference(&expected).collect();
    assert!(
        missed.is_empty() && extra.is_empty(),
        "missed: {missed:#?}\nextra: {extra:#?}"
    );

    // Kinds the generator never injects must not appear on its data.
    assert!(!out.exceptions.iter().any(|e| matches!(
        e.kind,
        ExceptionKind::UnknownSettlementLine | ExceptionKind::MissingPayout
    )));
    // Every settlement line of an existing order is matched.
    assert_eq!(
        out.counts.orders_matched + out.counts.orders_unmatched,
        input.orders.len()
    );
}
