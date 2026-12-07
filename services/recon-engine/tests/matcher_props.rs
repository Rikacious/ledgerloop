//! Property tests for the matcher (no database).
//!
//! 1. Consistent data (every order settled with the contract fee, every batch paid out
//!    exactly, with or without a UTR) raises no exceptions and matches everything.
//! 2. On damaged data (lines dropped, amounts changed, UTRs removed, stray bank rows) the
//!    structural invariants still hold: nothing is matched twice, every delta is >= 0,
//!    and the counts add up.

use std::collections::{BTreeMap, HashSet};

use chrono::{Days, NaiveDate, TimeZone, Utc};
use proptest::prelude::*;
use recon_engine::recon::model::{BankRow, Input, Order, Output, SettlementLine, TxnType};
use recon_engine::recon::reconcile;
use recon_engine::recon::rules::{Tolerances, fee_for, mdr_bps};

const METHODS: [&str; 4] = ["upi", "card", "netbanking", "wallet"];

#[derive(Debug, Clone)]
struct OrderSpec {
    rupees: i64,
    method: usize,
    day: u64,
}

fn start() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()
}

/// Builds consistent data: one payment line per order (T+1 for UPI, T+2 otherwise), one
/// batch per settlement day, one gateway credit per batch. Days in `no_utr` get a bank row
/// without a reference.
fn consistent(specs: &[OrderSpec], no_utr: &HashSet<u64>) -> Input {
    let mut orders = Vec::new();
    let mut lines = Vec::new();
    for (i, s) in specs.iter().enumerate() {
        let n = i as i64 + 1;
        let method = METHODS[s.method];
        let amount = s.rupees * 100;
        let business_date = start() + Days::new(s.day);
        let settled_on = business_date + Days::new(if method == "upi" { 1 } else { 2 });
        orders.push(Order {
            id: n,
            order_id: format!("ORD-{n}"),
            business_date,
            amount_paise: amount,
            payment_method: method.into(),
            payment_id: format!("pay_{n}"),
            refunded_paise: 0,
        });
        let (fee, gst) = fee_for(amount, mdr_bps(method).unwrap());
        lines.push(SettlementLine {
            id: n,
            txn_id: format!("pay_{n}"),
            txn_type: TxnType::Payment,
            payment_id: format!("pay_{n}"),
            order_ref: format!("ORD-{n}"),
            settlement_id: format!("setl_{settled_on}"),
            settlement_utr: Some(format!("UTR{settled_on}")),
            settled_on,
            txn_at: Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap()
                + chrono::Duration::days(s.day as i64),
            method: method.into(),
            gross_paise: amount,
            fee_paise: fee,
            gst_paise: gst,
            net_paise: amount - fee - gst,
        });
    }
    let mut nets: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    for l in &lines {
        *nets.entry(l.settled_on).or_default() += l.net_paise;
    }
    let bank_rows = nets
        .into_iter()
        .enumerate()
        .map(|(i, (on, net))| {
            let offset = (on - start()).num_days() as u64;
            BankRow {
                id: i as i64 + 1,
                value_date: on,
                narration: "NEFT CR-DEMOPG PAYMENTS PVT LTD".into(),
                ref_no: (!no_utr.contains(&offset)).then(|| format!("UTR{on}")),
                amount_paise: net,
                fingerprint: [i as u8; 32],
            }
        })
        .collect();
    Input {
        as_of: start() + Days::new(40),
        orders,
        lines,
        bank_rows,
    }
}

fn order_specs() -> impl Strategy<Value = Vec<OrderSpec>> {
    prop::collection::vec(
        (49i64..50_000, 0usize..4, 0u64..20).prop_map(|(rupees, method, day)| OrderSpec {
            rupees,
            method,
            day,
        }),
        1..60,
    )
}

fn check_invariants(input: &Input, out: &Output) {
    let orders: HashSet<i64> = out.order_matches.iter().map(|m| m.order_id).collect();
    let lines: HashSet<i64> = out
        .order_matches
        .iter()
        .map(|m| m.settlement_line_id)
        .collect();
    assert_eq!(
        orders.len(),
        out.order_matches.len(),
        "an order matched twice"
    );
    assert_eq!(lines.len(), out.order_matches.len(), "a line matched twice");

    let batches: HashSet<&str> = out
        .batch_matches
        .iter()
        .map(|m| m.settlement_id.as_str())
        .collect();
    let rows: HashSet<i64> = out
        .batch_matches
        .iter()
        .map(|m| m.bank_transaction_id)
        .collect();
    assert_eq!(
        batches.len(),
        out.batch_matches.len(),
        "a batch matched twice"
    );
    assert_eq!(
        rows.len(),
        out.batch_matches.len(),
        "a bank row matched twice"
    );

    assert_eq!(
        out.counts.orders_matched + out.counts.orders_unmatched,
        input.orders.len()
    );
    assert!(out.exceptions.iter().all(|e| e.delta_paise >= 0));
    let keys: HashSet<&str> = out.exceptions.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(keys.len(), out.exceptions.len(), "duplicate exception key");
}

proptest! {
    #[test]
    fn consistent_data_raises_no_exceptions(
        specs in order_specs(),
        no_utr in prop::collection::hash_set(0u64..25, 0..10),
    ) {
        let input = consistent(&specs, &no_utr);
        let out = reconcile(&input, &Tolerances::default());
        check_invariants(&input, &out);
        prop_assert!(out.exceptions.is_empty(), "unexpected: {:?}", out.exceptions);
        prop_assert_eq!(out.counts.orders_matched, specs.len());
        prop_assert_eq!(out.counts.batches_unmatched, 0);
        prop_assert_eq!(out.counts.bank_rows_unmatched, 0);
    }

    #[test]
    fn invariants_hold_on_damaged_data(
        specs in order_specs(),
        no_utr in prop::collection::hash_set(0u64..25, 0..10),
        drop_lines in prop::collection::hash_set(0usize..60, 0..10),
        nudge_rows in prop::collection::vec((0usize..30, -5_000i64..5_000), 0..6),
        stray in prop::collection::vec((0u64..25, 100i64..5_000_000, any::<bool>()), 0..5),
    ) {
        let mut input = consistent(&specs, &no_utr);
        let mut i = 0;
        input.lines.retain(|_| { i += 1; !drop_lines.contains(&(i - 1)) });
        for (row, delta) in nudge_rows {
            if let Some(r) = input.bank_rows.get_mut(row) {
                r.amount_paise += delta;
            }
        }
        for (k, (day, amount, with_ref)) in stray.into_iter().enumerate() {
            input.bank_rows.push(BankRow {
                id: 10_000 + k as i64,
                value_date: start() + Days::new(day),
                narration: "NEFT CR-DEMOPG PAYMENTS PVT LTD".into(),
                ref_no: with_ref.then(|| format!("STRAY{k}")),
                amount_paise: amount,
                fingerprint: [200 + k as u8; 32],
            });
        }
        let out = reconcile(&input, &Tolerances::default());
        check_invariants(&input, &out);
    }
}
