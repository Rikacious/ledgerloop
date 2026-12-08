//! Stage 5 (DOCUMENTATION §7.10): approved payables ↔ bank debits.
//!
//! A rule cascade, strongest evidence first. Each rule runs over every payable before the
//! next rule starts, so a weaker rule can never take a debit that a stronger one would have
//! given to another payable:
//! 1. reference: the narration names the supplier and the invoice number. The payable takes
//!    that debit whatever its amount; an amount that neither the total nor TDS explains is a
//!    `payment_mismatch`.
//! 2. amount: the narration names the supplier; the debit is the exact total.
//! 3. tds: the narration names the supplier; the debit is within ₹1 of the total net of TDS
//!    at one rate. Accepted only if the pair is mutually unique.
//! 4. combined: a leftover debit that names a supplier and pays the only subset (two or more)
//!    of that supplier's open payables adding up to it.
//!
//! A debit is a candidate for a payable only inside the payment window (invoice date to
//! `PAYABLE_WINDOW_DAYS` later). Afterwards, a leftover debit naming a known supplier is a
//! `duplicate_payment` if it repeats a payment already matched, else an `unexplained_debit`;
//! an unmatched payable past its due date is an `overdue_payable`. Debits that name no
//! supplier (rent, salary, taxes) are outside this stage's scope and raise nothing.
//!
//! Pure and deterministic, like the rest of the matcher: inputs are sorted first, and no
//! decision depends on HashMap iteration order.

use std::collections::HashMap;

use chrono::{Days, NaiveDate};

use super::model::{
    BankRow, Exception, ExceptionKind, Input, Output, PayableMatch, PayableMatchMethod, PayableRow,
};
use super::rules::{
    GATEWAY_NARRATION_MARKER, MAX_SUBSET_CANDIDATES, MIN_KEY_LEN, MIN_REFERENCE_LEN, NAME_KEY_LEN,
    PAYABLE_DUE_DAYS, PAYABLE_WINDOW_DAYS, TDS_RATES_BP, TDS_TOLERANCE_PAISE, tds_exact,
};
use super::subset::{SubsetSearch, find_unique_subset};
use crate::money::format_rupees;

/// Uppercase letters and digits only: how narrations, names and invoice numbers compare.
pub fn squash(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// The supplier key matched against narrations: the first `NAME_KEY_LEN` letters and digits
/// of the name, after a leading "M/S". `None` if that leaves fewer than `MIN_KEY_LEN`.
pub fn name_key(name: &str) -> Option<String> {
    let trimmed = name.trim_start();
    let name = match trimmed.get(..3) {
        Some(prefix) if prefix.eq_ignore_ascii_case("m/s") => &trimmed[3..],
        _ => trimmed,
    };
    let key: String = squash(name).chars().take(NAME_KEY_LEN).collect();
    (key.len() >= MIN_KEY_LEN).then_some(key)
}

/// The TDS rate that explains paying `paid` against this payable, if exactly one does.
fn tds_rate(p: &PayableRow, paid: i64) -> Option<i64> {
    let taxable = p.taxable_paise?;
    let mut rates = TDS_RATES_BP.into_iter().filter(|&bp| {
        let tds = tds_exact(taxable, bp);
        tds > 0 && (paid - (p.total_paise - tds)).abs() <= TDS_TOLERANCE_PAISE
    });
    match (rates.next(), rates.next()) {
        (Some(bp), None) => Some(bp),
        _ => None,
    }
}

/// Does `paid` settle the payable: the exact total, or the total net of TDS?
fn explains(p: &PayableRow, paid: i64) -> Option<Option<i64>> {
    if paid == p.total_paise {
        Some(None)
    } else {
        tds_rate(p, paid).map(Some)
    }
}

struct Debit<'a> {
    row: &'a BankRow,
    narration: String,
    paid: i64,
}

struct Open<'a> {
    p: &'a PayableRow,
    key: Option<String>,
    reference: Option<String>,
}

impl Open<'_> {
    fn in_window(&self, d: &Debit) -> bool {
        let last = self.p.invoice_date + Days::new(PAYABLE_WINDOW_DAYS as u64);
        (self.p.invoice_date..=last).contains(&d.row.value_date)
    }

    fn bill(&self) -> String {
        let p = self.p;
        format!("{}/{}/{}", p.supplier_gstin, p.financial_year, p.invoice_no)
    }
}

fn rupees(paise: i64) -> String {
    format_rupees(paise, true)
}

pub(super) fn match_payables(input: &Input, out: &mut Output, exceptions: &mut Vec<Exception>) {
    let mut debits: Vec<Debit> = input
        .bank_rows
        .iter()
        .filter(|r| r.amount_paise < 0 && !r.narration.contains(GATEWAY_NARRATION_MARKER))
        .map(|row| Debit {
            row,
            narration: squash(&row.narration),
            paid: -row.amount_paise,
        })
        .collect();
    debits.sort_by_key(|d| (d.row.value_date, d.row.id));

    let mut open: Vec<Open> = input
        .payables
        .iter()
        .map(|p| {
            let reference = squash(&p.invoice_no);
            Open {
                p,
                key: name_key(&p.supplier_name),
                reference: (reference.len() >= MIN_REFERENCE_LEN).then_some(reference),
            }
        })
        .collect();
    open.sort_by_key(|o| (o.p.invoice_date, o.p.id));

    // Candidates per payable: debits inside its window that name its supplier, in
    // (value_date, id) order. One pass over the debits per distinct supplier key.
    let mut by_key: HashMap<&str, Vec<usize>> = HashMap::new();
    for o in &open {
        if let Some(k) = o.key.as_deref() {
            by_key.entry(k).or_insert_with(|| {
                (0..debits.len())
                    .filter(|&di| debits[di].narration.contains(k))
                    .collect()
            });
        }
    }
    let candidates: Vec<Vec<usize>> = open
        .iter()
        .map(|o| match o.key.as_deref() {
            Some(k) => by_key[k]
                .iter()
                .copied()
                .filter(|&di| o.in_window(&debits[di]))
                .collect(),
            None => Vec::new(),
        })
        .collect();
    // The reverse: for each debit, the payables it is a candidate for, in payable order.
    let mut claimants: Vec<Vec<usize>> = vec![Vec::new(); debits.len()];
    for (pi, dis) in candidates.iter().enumerate() {
        for &di in dis {
            claimants[di].push(pi);
        }
    }

    let mut debit_used = vec![false; debits.len()];
    let mut matched: Vec<Option<(usize, PayableMatchMethod, Option<i64>)>> = vec![None; open.len()];

    // 1. Reference: the earliest free debit naming this invoice takes it, whatever the amount.
    for (pi, o) in open.iter().enumerate() {
        let Some(reference) = o.reference.as_deref() else {
            continue;
        };
        let hit = candidates[pi]
            .iter()
            .copied()
            .find(|&di| !debit_used[di] && debits[di].narration.contains(reference));
        if let Some(di) = hit {
            debit_used[di] = true;
            let explained = explains(o.p, debits[di].paid);
            matched[pi] = Some((di, PayableMatchMethod::Reference, explained.flatten()));
            if explained.is_none() {
                exceptions.push(mismatch(o, &debits[di]));
            }
        }
    }

    // 2. Amount: the earliest free debit for exactly the total. A supplier's payables with the
    //    same total pair with its debits in date order; either way every one is paid.
    for (pi, o) in open.iter().enumerate() {
        if matched[pi].is_some() {
            continue;
        }
        let hit = candidates[pi]
            .iter()
            .copied()
            .find(|&di| !debit_used[di] && debits[di].paid == o.p.total_paise);
        if let Some(di) = hit {
            debit_used[di] = true;
            matched[pi] = Some((di, PayableMatchMethod::Amount, None));
        }
    }

    // 3. TDS: a tolerance, so only a mutually unique pair is accepted (as in the batch
    //    tolerance pass): the payable has one such debit, and the debit one such payable.
    let mut pairs: Vec<(usize, usize, i64)> = Vec::new();
    for (pi, o) in open.iter().enumerate() {
        if matched[pi].is_some() {
            continue;
        }
        for &di in &candidates[pi] {
            if !debit_used[di]
                && debits[di].paid < o.p.total_paise
                && let Some(bp) = tds_rate(o.p, debits[di].paid)
            {
                pairs.push((pi, di, bp));
            }
        }
    }
    let mut per_payable: HashMap<usize, usize> = HashMap::new();
    let mut per_debit: HashMap<usize, usize> = HashMap::new();
    for &(pi, di, _) in &pairs {
        *per_payable.entry(pi).or_default() += 1;
        *per_debit.entry(di).or_default() += 1;
    }
    for (pi, di, bp) in pairs {
        if per_payable[&pi] == 1 && per_debit[&di] == 1 {
            debit_used[di] = true;
            matched[pi] = Some((di, PayableMatchMethod::Tds, Some(bp)));
        }
    }

    // 4. Combined: a leftover debit paying several open payables of one supplier.
    let mut notes: HashMap<usize, String> = HashMap::new();
    for di in 0..debits.len() {
        if debit_used[di] {
            continue;
        }
        let members: Vec<usize> = claimants[di]
            .iter()
            .copied()
            .filter(|&pi| matched[pi].is_none())
            .collect();
        // One supplier: the GSTIN of the first candidate (several suppliers whose names share
        // a key would make the debit's payee unclear, so then nothing is combined).
        let Some(&first) = members.first() else {
            continue;
        };
        let gstin = &open[first].p.supplier_gstin;
        if members.len() < 2
            || members
                .iter()
                .any(|&pi| &open[pi].p.supplier_gstin != gstin)
        {
            continue;
        }
        if members.len() > MAX_SUBSET_CANDIDATES {
            notes.insert(
                di,
                format!(
                    " (combined-payment search skipped: {} open payables, limit {MAX_SUBSET_CANDIDATES})",
                    members.len()
                ),
            );
            continue;
        }
        let amounts: Vec<i64> = members.iter().map(|&pi| open[pi].p.total_paise).collect();
        match find_unique_subset(&amounts, debits[di].paid) {
            SubsetSearch::Unique(mask) if mask.count_ones() >= 2 => {
                debit_used[di] = true;
                for (i, &pi) in members.iter().enumerate() {
                    if mask & (1 << i) != 0 {
                        matched[pi] = Some((di, PayableMatchMethod::Combined, None));
                    }
                }
            }
            SubsetSearch::Ambiguous => {
                notes.insert(
                    di,
                    format!(
                        " (more than one set of the supplier's {} open payables adds up to it)",
                        members.len()
                    ),
                );
            }
            _ => {}
        }
    }

    // Results, in payable order.
    for (pi, o) in open.iter().enumerate() {
        match matched[pi] {
            Some((di, method, tds_rate_bp)) => {
                out.counts.payables_matched += 1;
                out.payable_matches.push(PayableMatch {
                    payable_id: o.p.id,
                    bank_transaction_id: debits[di].row.id,
                    method,
                    paid_paise: debits[di].paid,
                    tds_rate_bp,
                });
            }
            None => {
                out.counts.payables_unmatched += 1;
                let due = o.p.invoice_date + Days::new(PAYABLE_DUE_DAYS as u64);
                if due <= input.as_of {
                    exceptions.push(overdue(o, due, input.as_of));
                }
            }
        }
    }

    // Leftover debits that name a supplier: a repeat of a matched payment, or unexplained.
    let mut known: Vec<(usize, &str)> = by_key
        .iter()
        .flat_map(|(k, dis)| dis.iter().map(move |&di| (di, *k)))
        .collect();
    known.sort_unstable();
    known.dedup_by_key(|(di, _)| *di);
    for (di, _) in known {
        if debit_used[di] {
            continue;
        }
        let d = &debits[di];
        let repeat = claimants[di].iter().copied().find(|&pi| {
            let o = &open[pi];
            let names_invoice = o
                .reference
                .as_deref()
                .is_some_and(|r| d.narration.contains(r));
            matched[pi].is_some() && (names_invoice || explains(o.p, d.paid).is_some())
        });
        let mut e = match repeat {
            Some(pi) => duplicate(&open[pi], d, &debits[matched[pi].unwrap().0]),
            None => unexplained(d, notes.get(&di).map_or("", String::as_str)),
        };
        e.bank_transaction_id = Some(d.row.id);
        e.bank_ref = d.row.ref_no.clone();
        e.bank_date = Some(d.row.value_date);
        exceptions.push(e);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn mismatch(o: &Open, d: &Debit) -> Exception {
    let p = o.p;
    let diff = d.paid - p.total_paise;
    let mut e = Exception::new(
        ExceptionKind::PaymentMismatch,
        &o.bill(),
        d.row.value_date,
        diff.abs(),
        format!(
            "invoice {} of {} for {}: paid {} on {} ({} by {}, not explained by TDS)",
            p.invoice_no,
            p.supplier_name,
            rupees(p.total_paise),
            rupees(d.paid),
            d.row.value_date,
            if diff < 0 { "short" } else { "over" },
            rupees(diff.abs()),
        ),
    );
    e.payable_id = Some(p.id);
    e.bank_transaction_id = Some(d.row.id);
    e.bank_ref = d.row.ref_no.clone();
    e.bank_date = Some(d.row.value_date);
    e
}

fn overdue(o: &Open, due: NaiveDate, as_of: NaiveDate) -> Exception {
    let p = o.p;
    let mut e = Exception::new(
        ExceptionKind::OverduePayable,
        &o.bill(),
        due,
        p.total_paise,
        format!(
            "invoice {} of {} dated {} for {} unpaid; due {} (+{PAYABLE_DUE_DAYS} days), {} days overdue on {}",
            p.invoice_no,
            p.supplier_name,
            p.invoice_date,
            rupees(p.total_paise),
            due,
            (as_of - due).num_days(),
            as_of
        ),
    );
    e.payable_id = Some(p.id);
    e
}

fn duplicate(o: &Open, d: &Debit, first: &Debit) -> Exception {
    let p = o.p;
    let mut e = Exception::new(
        ExceptionKind::DuplicatePayment,
        &hex(&d.row.fingerprint),
        d.row.value_date,
        d.paid,
        format!(
            "debit of {} on {} repeats the payment of invoice {} of {} already made on {}",
            rupees(d.paid),
            d.row.value_date,
            p.invoice_no,
            p.supplier_name,
            first.row.value_date
        ),
    );
    e.payable_id = Some(p.id);
    e
}

fn unexplained(d: &Debit, note: &str) -> Exception {
    Exception::new(
        ExceptionKind::UnexplainedDebit,
        &hex(&d.row.fingerprint),
        d.row.value_date,
        d.paid,
        format!(
            "debit of {} on {} ({}) names a supplier but pays none of its open payables{note}",
            rupees(d.paid),
            d.row.value_date,
            d.row.narration
        ),
    )
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::recon::model::{Input, PayableMatchMethod as M};
    use crate::recon::reconcile;
    use crate::recon::rules::Tolerances;

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    const KAVERI: (&str, &str) = ("29AAGCB7383J1Z4", "Kaveri Office Supplies");
    const KONKAN: (&str, &str) = ("27AAPFU0939F1ZV", "M/s Konkan Cartons");

    #[derive(Default)]
    struct Case {
        payables: Vec<PayableRow>,
        bank: Vec<BankRow>,
    }

    impl Case {
        fn payable(
            &mut self,
            supplier: (&str, &str),
            no: &str,
            on: NaiveDate,
            total: i64,
            taxable: Option<i64>,
        ) -> i64 {
            let id = self.payables.len() as i64 + 1;
            self.payables.push(PayableRow {
                id,
                supplier_gstin: supplier.0.into(),
                supplier_name: supplier.1.into(),
                invoice_no: no.into(),
                invoice_date: on,
                financial_year: "2026-27".into(),
                total_paise: total,
                taxable_paise: taxable,
            });
            id
        }

        fn debit(&mut self, on: NaiveDate, narration: &str, paid: i64) -> i64 {
            let id = self.bank.len() as i64 + 100;
            let mut fingerprint = [0u8; 32];
            fingerprint[..8].copy_from_slice(&id.to_be_bytes());
            self.bank.push(BankRow {
                id,
                value_date: on,
                narration: narration.into(),
                ref_no: Some(format!("N{id:015}")),
                amount_paise: -paid,
                fingerprint,
            });
            id
        }

        fn run(&self, as_of: NaiveDate) -> Output {
            reconcile(
                &Input {
                    as_of,
                    orders: Vec::new(),
                    lines: Vec::new(),
                    bank_rows: self.bank.clone(),
                    payables: self.payables.clone(),
                },
                &Tolerances::default(),
            )
        }
    }

    fn matches(out: &Output) -> Vec<(i64, i64, M, Option<i64>)> {
        out.payable_matches
            .iter()
            .map(|m| (m.payable_id, m.bank_transaction_id, m.method, m.tds_rate_bp))
            .collect()
    }

    fn kinds(out: &Output) -> Vec<(ExceptionKind, i64, Option<i64>)> {
        out.exceptions
            .iter()
            .map(|e| (e.kind, e.delta_paise, e.payable_id))
            .collect()
    }

    #[test]
    fn keys_and_references() {
        assert_eq!(
            name_key("M/s Konkan Cartons").as_deref(),
            Some("KONKANCARTON")
        );
        assert_eq!(
            name_key("Kaveri Office Supplies").as_deref(),
            Some("KAVERIOFFICE")
        );
        assert_eq!(name_key("A B C"), None); // too short to trust
        assert_eq!(
            squash("NEFT DR-KONKAN CARTONS-INV/26-27/0042"),
            "NEFTDRKONKANCARTONSINV26270042"
        );
    }

    #[test]
    fn each_rule_matches_its_own_case() {
        let mut c = Case::default();
        let reference = c.payable(
            KAVERI,
            "INV/26-27/0042",
            day(10, 1),
            1_180_000,
            Some(1_000_000),
        );
        let amount = c.payable(KAVERI, "INV/26-27/0043", day(10, 2), 590_000, Some(500_000));
        let tds = c.payable(
            KONKAN,
            "SG-2627-00007",
            day(10, 3),
            2_360_000,
            Some(2_000_000),
        );
        let d1 = c.debit(
            day(10, 20),
            "NEFT DR-KAVERI OFFICE SUPPLI-INV/26-27/0042",
            1_180_000,
        );
        let d2 = c.debit(day(10, 21), "NEFT DR-KAVERI OFFICE SUPPLI", 590_000);
        // 2% of Rs 20,000 = Rs 400 deducted.
        let d3 = c.debit(day(10, 22), "IMPS/P2A/KONKAN CARTONS/PAYMENT", 2_320_000);
        c.debit(day(10, 31), "NEFT DR-SALARY PAYOUT OCT", 64_000_000); // names no supplier
        let out = c.run(day(10, 31));
        assert_eq!(
            matches(&out),
            vec![
                (reference, d1, M::Reference, None),
                (amount, d2, M::Amount, None),
                (tds, d3, M::Tds, Some(200)),
            ]
        );
        assert!(out.exceptions.is_empty(), "{:?}", out.exceptions);
        assert_eq!(out.counts.payables_matched, 3);
    }

    #[test]
    fn a_reference_payment_for_the_wrong_amount_is_a_mismatch() {
        let mut c = Case::default();
        let p = c.payable(KAVERI, "T26270042", day(10, 1), 1_180_000, Some(1_000_000));
        let d = c.debit(
            day(10, 9),
            "NEFT DR-KAVERI OFFICE SUPPLI-T26270042",
            1_150_000,
        );
        let out = c.run(day(10, 31));
        assert_eq!(matches(&out), vec![(p, d, M::Reference, None)]);
        assert_eq!(
            kinds(&out),
            vec![(ExceptionKind::PaymentMismatch, 30_000, Some(p))]
        );
        assert!(out.exceptions[0].detail.contains("short by"));
        assert_eq!(
            out.exceptions[0].key,
            "payment_mismatch:29AAGCB7383J1Z4/2026-27/T26270042"
        );
    }

    #[test]
    fn a_reference_payment_net_of_tds_is_not_a_mismatch() {
        let mut c = Case::default();
        let p = c.payable(KAVERI, "T26270042", day(10, 1), 1_180_000, Some(1_000_000));
        // 1% of Rs 10,000 = Rs 100, so Rs 11,700; paid rounded to the rupee is still within Rs 1.
        let d = c.debit(
            day(10, 9),
            "NEFT DR-KAVERI OFFICE SUPPLI-T26270042",
            1_170_000,
        );
        let out = c.run(day(10, 31));
        assert_eq!(matches(&out), vec![(p, d, M::Reference, Some(100))]);
        assert!(out.exceptions.is_empty());
    }

    #[test]
    fn a_reference_beats_an_earlier_payable_with_the_same_amount() {
        let mut c = Case::default();
        let earlier = c.payable(KAVERI, "INV/26-27/0001", day(10, 1), 590_000, None);
        let named = c.payable(KAVERI, "INV/26-27/0002", day(10, 2), 590_000, None);
        let d = c.debit(
            day(10, 10),
            "NEFT DR-KAVERI OFFICE SUPPLI-INV/26-27/0002",
            590_000,
        );
        let out = c.run(day(10, 31));
        assert_eq!(matches(&out), vec![(named, d, M::Reference, None)]);
        assert_eq!(out.counts.payables_unmatched, 1);
        assert!(out.payable_matches.iter().all(|m| m.payable_id != earlier));
    }

    #[test]
    fn equal_totals_of_one_supplier_pair_in_date_order() {
        let mut c = Case::default();
        let a = c.payable(KAVERI, "A1", day(10, 1), 590_000, None);
        let b = c.payable(KAVERI, "A2", day(10, 5), 590_000, None);
        let d1 = c.debit(day(10, 10), "NEFT DR-KAVERI OFFICE", 590_000);
        let d2 = c.debit(day(10, 12), "NEFT DR-KAVERI OFFICE", 590_000);
        let out = c.run(day(10, 31));
        assert_eq!(
            matches(&out),
            vec![(a, d1, M::Amount, None), (b, d2, M::Amount, None)]
        );
    }

    #[test]
    fn tds_needs_a_mutually_unique_pair_and_a_taxable_value() {
        let mut c = Case::default();
        // Both payables would be paid net of 1% TDS by the same debit: ambiguous.
        c.payable(KAVERI, "A1", day(10, 1), 1_180_000, Some(1_000_000));
        c.payable(KAVERI, "A2", day(10, 2), 1_180_000, Some(1_000_000));
        c.debit(day(10, 10), "NEFT DR-KAVERI OFFICE", 1_170_000);
        // No taxable value: the TDS rule can't apply.
        c.payable(KONKAN, "B1", day(10, 3), 2_360_000, None);
        c.debit(day(10, 11), "NEFT DR-KONKAN CARTONS", 2_320_000);
        let out = c.run(day(10, 31));
        assert!(out.payable_matches.is_empty());
        let kinds: Vec<_> = out.exceptions.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, vec![ExceptionKind::UnexplainedDebit; 2]);
    }

    #[test]
    fn one_debit_paying_three_of_four_open_invoices_is_combined() {
        let mut c = Case::default();
        let a = c.payable(KONKAN, "C1", day(10, 1), 100_000, None);
        let b = c.payable(KONKAN, "C2", day(10, 2), 250_000, None);
        c.payable(KONKAN, "C3", day(10, 3), 999_900, None); // not paid yet
        let d = c.payable(KONKAN, "C4", day(10, 4), 40_000, None);
        let debit = c.debit(day(10, 12), "NEFT DR-KONKAN CARTONS", 390_000);
        let out = c.run(day(10, 31));
        assert_eq!(
            matches(&out),
            vec![
                (a, debit, M::Combined, None),
                (b, debit, M::Combined, None),
                (d, debit, M::Combined, None),
            ]
        );
        assert!(out.exceptions.is_empty());
        assert_eq!(out.counts.payables_unmatched, 1);
    }

    #[test]
    fn an_ambiguous_combination_is_left_unexplained_with_a_note() {
        let mut c = Case::default();
        for (no, total) in [("C1", 100_000), ("C2", 200_000), ("C3", 300_000)] {
            c.payable(KONKAN, no, day(10, 1), total, None);
        }
        c.debit(day(10, 12), "NEFT DR-KONKAN CARTONS", 300_000); // C3, or C1 + C2?
        let out = c.run(day(10, 31));
        // A single exact payment is not ambiguous: the amount rule takes it first.
        assert_eq!(out.payable_matches.len(), 1);
        assert_eq!(out.payable_matches[0].method, M::Amount);

        let mut c = Case::default();
        for (no, total) in [
            ("C1", 100_000),
            ("C2", 200_000),
            ("C3", 150_000),
            ("C4", 150_000),
        ] {
            c.payable(KONKAN, no, day(10, 1), total, None);
        }
        c.debit(day(10, 12), "NEFT DR-KONKAN CARTONS", 300_000); // C1+C2, or C3+C4
        let out = c.run(day(10, 31));
        assert!(out.payable_matches.is_empty());
        assert_eq!(out.exceptions.len(), 1);
        assert!(
            out.exceptions[0].detail.contains("more than one set"),
            "{}",
            out.exceptions[0].detail
        );
    }

    #[test]
    fn a_second_payment_is_a_duplicate() {
        let mut c = Case::default();
        let p = c.payable(KAVERI, "INV/26-27/0042", day(10, 1), 1_180_000, None);
        let first = c.debit(
            day(10, 9),
            "NEFT DR-KAVERI OFFICE SUPPLI-INV/26-27/0042",
            1_180_000,
        );
        let again = c.debit(
            day(10, 12),
            "NEFT DR-KAVERI OFFICE SUPPLI-INV/26-27/0042",
            1_180_000,
        );
        // A repeat by amount alone, of an invoice paid by amount, is caught too.
        let q = c.payable(KONKAN, "X1", day(10, 2), 47_200, None);
        c.debit(day(10, 10), "NEFT DR-KONKAN CARTONS", 47_200);
        c.debit(day(10, 15), "NEFT DR-KONKAN CARTONS", 47_200);
        let out = c.run(day(10, 31));
        assert_eq!(matches(&out)[0], (p, first, M::Reference, None));
        let mut dups: Vec<_> = kinds(&out)
            .into_iter()
            .filter(|k| k.0 == ExceptionKind::DuplicatePayment)
            .collect();
        dups.sort_by_key(|k| k.2);
        assert_eq!(
            dups,
            vec![
                (ExceptionKind::DuplicatePayment, 1_180_000, Some(p)),
                (ExceptionKind::DuplicatePayment, 47_200, Some(q)),
            ]
        );
        assert_eq!(out.exceptions.len(), 2);
        let dup = out
            .exceptions
            .iter()
            .find(|e| e.payable_id == Some(p))
            .unwrap();
        assert_eq!(dup.bank_transaction_id, Some(again));
    }

    #[test]
    fn unpaid_is_overdue_only_after_the_due_date() {
        let mut c = Case::default();
        let old = c.payable(KAVERI, "OLD-1", day(9, 1), 500_000, None);
        c.payable(KAVERI, "NEW-1", day(10, 20), 600_000, None);
        let out = c.run(day(10, 16)); // due 2026-10-16 for the first
        assert_eq!(
            kinds(&out),
            vec![(ExceptionKind::OverduePayable, 500_000, Some(old))]
        );
        assert_eq!(out.exceptions[0].business_date, day(10, 16));
        assert!(c.run(day(10, 15)).exceptions.is_empty());
    }

    #[test]
    fn debits_outside_the_window_or_from_the_gateway_are_not_payments() {
        let mut c = Case::default();
        c.payable(KAVERI, "W1", day(10, 10), 500_000, None);
        let early = c.debit(day(10, 9), "NEFT DR-KAVERI OFFICE", 500_000); // before the invoice
        c.debit(
            day(10, 12),
            "NEFT DR-DEMOPG PAYMENTS KAVERI OFFICE",
            500_000,
        ); // gateway
        let out = c.run(day(10, 20));
        assert!(out.payable_matches.is_empty());
        let mut found: Vec<_> = out
            .exceptions
            .iter()
            .map(|e| (e.kind, e.bank_transaction_id))
            .collect();
        found.sort();
        // The gateway debit belongs to stage 2 (an orphan); the early debit is unexplained.
        assert_eq!(
            found,
            vec![
                (ExceptionKind::OrphanBankCredit, Some(early + 1)),
                (ExceptionKind::UnexplainedDebit, Some(early)),
            ]
        );
    }

    #[test]
    fn output_does_not_depend_on_input_order() {
        let mut c = Case::default();
        c.payable(KONKAN, "C1", day(10, 1), 100_000, None);
        c.payable(KONKAN, "C2", day(10, 2), 250_000, None);
        c.payable(
            KAVERI,
            "INV/26-27/0042",
            day(10, 1),
            1_180_000,
            Some(1_000_000),
        );
        c.payable(KAVERI, "OLD", day(8, 1), 70_000, None);
        c.debit(day(10, 12), "NEFT DR-KONKAN CARTONS", 350_000);
        c.debit(
            day(10, 9),
            "NEFT DR-KAVERI OFFICE SUPPLI-INV/26-27/0042",
            1_150_000,
        );
        c.debit(day(10, 13), "NEFT DR-KAVERI OFFICE SUPPLI", 999_900);
        let a = c.run(day(10, 31));
        c.payables.reverse();
        c.bank.reverse();
        let b = c.run(day(10, 31));
        assert_eq!(a.payable_matches.len(), 3);
        assert_eq!(a.exceptions.len(), 3); // mismatch, overdue, unexplained
        let mut am = a.payable_matches.clone();
        let mut bm = b.payable_matches.clone();
        am.sort_by_key(|m| m.payable_id);
        bm.sort_by_key(|m| m.payable_id);
        assert_eq!(am, bm);
        assert_eq!(a.exceptions, b.exceptions);
    }
}
