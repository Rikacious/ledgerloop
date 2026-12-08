//! Property tests for the matcher (no database).
//!
//! 1. Consistent data (every order settled with the contract fee, every batch paid out
//!    exactly, with or without a UTR) raises no exceptions and matches everything.
//! 2. On damaged data (lines dropped, amounts changed, UTRs removed, stray bank rows) the
//!    structural invariants still hold: nothing is matched twice (a bank row pays several
//!    batches only through Stage 4, and then exactly their sum), every delta is >= 0, and
//!    the counts add up.
//! 3. Stage 4: a no-UTR credit paying 2-3 batches is found whenever nothing else explains it.
//! 4. The meet-in-the-middle subset search agrees with plain enumeration.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Days, NaiveDate, TimeZone, Utc};
use proptest::prelude::*;
use recon_engine::recon::model::{
    BankRow, BatchMatchMethod, Input, Order, Output, SettlementLine, TxnType,
};
use recon_engine::recon::reconcile;
use recon_engine::recon::rules::{Tolerances, fee_for, mdr_bps};
use recon_engine::recon::subset::{SubsetSearch, find_unique_subset};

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
        payables: Vec::new(),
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
    assert_eq!(
        batches.len(),
        out.batch_matches.len(),
        "a batch matched twice"
    );
    // Per bank row: (methods used, sum of batch nets, bank amount, number of batches).
    let mut by_row: HashMap<i64, (HashSet<BatchMatchMethod>, i64, i64, usize)> = HashMap::new();
    for m in &out.batch_matches {
        let e = by_row.entry(m.bank_transaction_id).or_default();
        e.0.insert(m.method);
        e.1 += m.batch_net_paise;
        e.2 = m.bank_amount_paise;
        e.3 += 1;
    }
    for (row, (methods, net_sum, amount, n)) in by_row {
        assert_eq!(methods.len(), 1, "row {row} matched by two passes");
        let method = *methods.iter().next().unwrap();
        if method.is_many_to_one() {
            assert_eq!(net_sum, amount, "row {row}: many-to-one match is not exact");
        } else {
            assert_eq!(n, 1, "a bank row matched twice");
        }
    }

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

    #[test]
    fn a_sweep_is_found_when_nothing_else_explains_it(
        specs in order_specs(),
        pick in any::<prop::sample::Index>(),
        size in 2usize..=3,
    ) {
        // Every other batch is paid with its UTR, so only the sweep is left for Stage 4.
        let mut input = consistent(&specs, &HashSet::new());
        let n_rows = input.bank_rows.len();
        prop_assume!(n_rows >= size);
        let first = pick.index(n_rows - size + 1);
        let members: Vec<BankRow> = input.bank_rows.drain(first..first + size).collect();
        let last_day = members[size - 1].value_date;
        prop_assume!((last_day - members[0].value_date).num_days() <= 2);
        let total: i64 = members.iter().map(|r| r.amount_paise).sum();
        // Otherwise the tolerance pass (Stage 2) would rightly take the row for one batch.
        let tol = Tolerances::default();
        prop_assume!(members
            .iter()
            .all(|r| (total - r.amount_paise).abs() > tol.batch_tolerance(r.amount_paise)));
        input.bank_rows.push(BankRow {
            id: 9_999,
            value_date: last_day,
            narration: "NEFT CR-DEMOPG PAYMENTS PVT LTD".into(),
            ref_no: None,
            amount_paise: total,
            fingerprint: [255; 32],
        });

        let out = reconcile(&input, &tol);
        check_invariants(&input, &out);
        prop_assert!(out.exceptions.is_empty(), "unexpected: {:?}", out.exceptions);
        let mut swept: Vec<String> = out
            .batch_matches
            .iter()
            .filter(|m| m.bank_transaction_id == 9_999)
            .inspect(|m| assert_eq!(m.method, BatchMatchMethod::SubsetSum))
            .map(|m| m.settlement_id.clone())
            .collect();
        swept.sort();
        let expected: Vec<String> =
            members.iter().map(|r| format!("setl_{}", r.value_date)).collect();
        prop_assert_eq!(swept, expected);
    }

    #[test]
    fn meet_in_the_middle_agrees_with_brute_force(
        amounts in prop::collection::vec(-60i64..60, 0..=12),
        target in -150i64..150,
    ) {
        let n = amounts.len();
        let solutions: Vec<u32> = (1u32..(1 << n))
            .filter(|&mask| {
                (0..n).filter(|&i| mask & (1 << i) != 0).map(|i| amounts[i]).sum::<i64>() == target
            })
            .collect();
        let expected = match solutions[..] {
            [] => SubsetSearch::NoSolution,
            [only] => SubsetSearch::Unique(only),
            _ => SubsetSearch::Ambiguous,
        };
        prop_assert_eq!(find_unique_subset(&amounts, target), expected);
    }
}
