//! The reconciliation algorithm (DOCUMENTATION §7.2). A pure function: rows in, matches and
//! exceptions out. No I/O, no clock, no randomness, and no dependence on HashMap iteration
//! order, so the same input always produces the same output.
//!
//! Stages:
//! 1. orders ↔ gateway payment lines (payment_id, then order_ref), with partial-payment,
//!    delay and missing-settlement checks;
//!    refunds: more refunded than the order says → duplicate refund;
//! 3. fee check on every payment line;
//! 2. settlement batches ↔ bank rows: by UTR, then exact amount in a date window, then a
//!    tolerance pass that only accepts a mutually unique candidate;
//! 4. many-to-one: a leftover no-UTR bank row that pays several leftover batches, found by
//!    day totals, then by an exact subset-sum that must have exactly one solution;
//! 5. payables ↔ bank debits (`payable_match`): reference, exact amount, net of TDS, then
//!    combined payments.
//!
//! (Stage numbers follow BUILD_PLAN.md; the fee check runs before batch matching here
//! because it only needs the lines.)

use std::collections::{BTreeMap, HashMap};

use chrono::{Days, NaiveDate};

use super::model::{
    BankRow, BatchMatch, BatchMatchMethod, Exception, ExceptionKind, Input, Order, OrderMatch,
    OrderMatchMethod, Output, SettlementLine, TxnType,
};
use super::rules::{
    GATEWAY_NARRATION_MARKER, MAX_SETTLEMENT_LAG_DAYS, MAX_SUBSET_CANDIDATES, Tolerances, fee_for,
    mdr_bps,
};
use super::subset::{SubsetSearch, find_unique_subset};
use crate::money::format_rupees;

pub fn reconcile(input: &Input, tol: &Tolerances) -> Output {
    let mut out = Output::default();
    let mut exceptions = Vec::new();

    match_orders(input, &mut out, &mut exceptions);
    check_refunds(input, &mut exceptions);
    check_fees(input, tol, &mut exceptions);
    match_batches(input, tol, &mut out, &mut exceptions);
    super::payable_match::match_payables(input, &mut out, &mut exceptions);

    exceptions.sort_by(|a, b| a.key.cmp(&b.key));
    out.exceptions = exceptions;
    out
}

fn rupees(paise: i64) -> String {
    format_rupees(paise, true)
}

// ---------------------------------------------------------------------------------------
// Stage 1: orders ↔ payment lines
// ---------------------------------------------------------------------------------------

fn match_orders(input: &Input, out: &mut Output, exceptions: &mut Vec<Exception>) {
    // Deterministic order: payments by (txn_at, id), orders by id.
    let mut payments: Vec<&SettlementLine> = input
        .lines
        .iter()
        .filter(|l| l.txn_type == TxnType::Payment)
        .collect();
    payments.sort_by_key(|l| (l.txn_at, l.id));
    let mut orders: Vec<&Order> = input.orders.iter().collect();
    orders.sort_by_key(|o| o.id);

    let mut by_payment_id: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_order_ref: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, line) in payments.iter().enumerate() {
        by_payment_id.entry(&line.payment_id).or_default().push(i);
        by_order_ref.entry(&line.order_ref).or_default().push(i);
    }

    let mut line_used = vec![false; payments.len()];
    let mut matched: Vec<Option<(usize, OrderMatchMethod)>> = vec![None; orders.len()];

    // Two passes, so a fallback match by order_ref can never take a line that another
    // order would have matched exactly by payment_id.
    let passes: [(OrderMatchMethod, &HashMap<&str, Vec<usize>>); 2] = [
        (OrderMatchMethod::PaymentId, &by_payment_id),
        (OrderMatchMethod::OrderRef, &by_order_ref),
    ];
    for (method, index) in passes {
        for (oi, order) in orders.iter().enumerate() {
            if matched[oi].is_some() {
                continue;
            }
            let key = match method {
                OrderMatchMethod::PaymentId => order.payment_id.as_str(),
                OrderMatchMethod::OrderRef => order.order_id.as_str(),
            };
            let free = index
                .get(key)
                .and_then(|ids| ids.iter().copied().find(|&li| !line_used[li]));
            if let Some(li) = free {
                line_used[li] = true;
                matched[oi] = Some((li, method));
            }
        }
    }

    for (oi, order) in orders.iter().enumerate() {
        let Some((li, method)) = matched[oi] else {
            out.counts.orders_unmatched += 1;
            // Only overdue orders are missing: one whose grace period hasn't ended by
            // `as_of` may still settle.
            let due = order.business_date + Days::new(MAX_SETTLEMENT_LAG_DAYS as u64);
            if due <= input.as_of {
                let mut e = Exception::new(
                    ExceptionKind::MissingSettlement,
                    &order.payment_id,
                    order.business_date,
                    order.amount_paise,
                    format!(
                        "order of {} on {} not settled by {} (T+{MAX_SETTLEMENT_LAG_DAYS} limit {due})",
                        rupees(order.amount_paise),
                        order.business_date,
                        input.as_of
                    ),
                );
                e.order_ref = Some(order.order_id.clone());
                e.payment_id = Some(order.payment_id.clone());
                exceptions.push(e);
            }
            continue;
        };

        let line = payments[li];
        out.counts.orders_matched += 1;
        out.order_matches.push(OrderMatch {
            order_id: order.id,
            settlement_line_id: line.id,
            method,
        });

        let shortfall = order.amount_paise - line.gross_paise;
        if shortfall > 0 {
            let mut e = Exception::new(
                ExceptionKind::PartialPayment,
                &order.payment_id,
                order.business_date,
                shortfall,
                format!(
                    "settled {} of order {}",
                    rupees(line.gross_paise),
                    rupees(order.amount_paise)
                ),
            );
            set_line_refs(&mut e, order, line);
            exceptions.push(e);
        }

        let lag = (line.settled_on - order.business_date).num_days();
        if lag > MAX_SETTLEMENT_LAG_DAYS {
            let mut e = Exception::new(
                ExceptionKind::DelayedSettlement,
                &order.payment_id,
                order.business_date,
                0,
                format!("settled T+{lag}, limit T+{MAX_SETTLEMENT_LAG_DAYS}"),
            );
            set_line_refs(&mut e, order, line);
            exceptions.push(e);
        }
    }

    for (li, line) in payments.iter().enumerate() {
        if !line_used[li] {
            exceptions.push(unknown_line(line));
        }
    }
}

fn set_line_refs(e: &mut Exception, order: &Order, line: &SettlementLine) {
    e.order_ref = Some(order.order_id.clone());
    e.payment_id = Some(order.payment_id.clone());
    e.txn_id = Some(line.txn_id.clone());
    e.settlement_id = Some(line.settlement_id.clone());
}

fn unknown_line(line: &SettlementLine) -> Exception {
    let mut e = Exception::new(
        ExceptionKind::UnknownSettlementLine,
        &line.txn_id,
        line.settled_on,
        line.gross_paise.abs(),
        format!(
            "{} of {} for order {:?} matches no imported order",
            match line.txn_type {
                TxnType::Payment => "payment",
                TxnType::Refund => "refund",
            },
            rupees(line.gross_paise),
            line.order_ref
        ),
    );
    e.payment_id = Some(line.payment_id.clone());
    e.txn_id = Some(line.txn_id.clone());
    e.settlement_id = Some(line.settlement_id.clone());
    e
}

// ---------------------------------------------------------------------------------------
// Refunds
// ---------------------------------------------------------------------------------------

/// The order export says how much was refunded. Refund lines are taken in time order; once
/// their total passes that amount, every further line (or the part of it over the limit)
/// is a duplicate refund.
fn check_refunds(input: &Input, exceptions: &mut Vec<Exception>) {
    let orders: HashMap<&str, &Order> = input
        .orders
        .iter()
        .map(|o| (o.payment_id.as_str(), o))
        .collect();
    let mut refunds: BTreeMap<&str, Vec<&SettlementLine>> = BTreeMap::new();
    for line in input.lines.iter().filter(|l| l.txn_type == TxnType::Refund) {
        refunds.entry(&line.payment_id).or_default().push(line);
    }

    for (payment_id, mut lines) in refunds {
        lines.sort_by(|a, b| (a.txn_at, &a.txn_id).cmp(&(b.txn_at, &b.txn_id)));
        let Some(order) = orders.get(payment_id) else {
            exceptions.extend(lines.into_iter().map(unknown_line));
            continue;
        };
        let mut refunded = 0;
        for line in lines {
            let amount = -line.gross_paise;
            refunded += amount;
            let excess = (refunded - order.refunded_paise).min(amount);
            if excess > 0 {
                let mut e = Exception::new(
                    ExceptionKind::DuplicateRefund,
                    &line.txn_id,
                    line.settled_on,
                    excess,
                    format!(
                        "refunds total {} but the order shows {} refunded",
                        rupees(refunded),
                        rupees(order.refunded_paise)
                    ),
                );
                set_line_refs(&mut e, order, line);
                exceptions.push(e);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Fee check
// ---------------------------------------------------------------------------------------

fn check_fees(input: &Input, tol: &Tolerances, exceptions: &mut Vec<Exception>) {
    for line in input
        .lines
        .iter()
        .filter(|l| l.txn_type == TxnType::Payment)
    {
        // The schema restricts methods to the four with a contract rate.
        let Some(bps) = mdr_bps(&line.method) else {
            continue;
        };
        let (fee, gst) = fee_for(line.gross_paise, bps);
        let excess = (line.fee_paise + line.gst_paise) - (fee + gst);
        if excess > tol.fee_paise {
            let mut e = Exception::new(
                ExceptionKind::ExcessFee,
                &line.txn_id,
                line.settled_on,
                excess,
                format!(
                    "charged fee {} + GST {}, contract {bps} bps gives {} + {}",
                    rupees(line.fee_paise),
                    rupees(line.gst_paise),
                    rupees(fee),
                    rupees(gst)
                ),
            );
            e.order_ref = Some(line.order_ref.clone());
            e.payment_id = Some(line.payment_id.clone());
            e.txn_id = Some(line.txn_id.clone());
            e.settlement_id = Some(line.settlement_id.clone());
            exceptions.push(e);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Stage 2: settlement batches ↔ bank rows
// ---------------------------------------------------------------------------------------

struct Batch<'a> {
    settlement_id: &'a str,
    utr: Option<&'a str>,
    settled_on: NaiveDate,
    net_paise: i64,
}

fn match_batches(
    input: &Input,
    tol: &Tolerances,
    out: &mut Output,
    exceptions: &mut Vec<Exception>,
) {
    let mut grouped: BTreeMap<&str, Batch> = BTreeMap::new();
    for line in &input.lines {
        let batch = grouped.entry(&line.settlement_id).or_insert(Batch {
            settlement_id: &line.settlement_id,
            utr: None,
            settled_on: line.settled_on,
            net_paise: 0,
        });
        batch.net_paise += line.net_paise;
        batch.settled_on = batch.settled_on.min(line.settled_on);
        if batch.utr.is_none() {
            batch.utr = line.settlement_utr.as_deref();
        }
    }
    // A batch whose lines cancel out moves no money, so there's nothing to find in the bank.
    let mut batches: Vec<Batch> = grouped.into_values().filter(|b| b.net_paise != 0).collect();
    batches.sort_by(|a, b| (a.settled_on, a.settlement_id).cmp(&(b.settled_on, b.settlement_id)));

    let mut rows: Vec<&BankRow> = input
        .bank_rows
        .iter()
        .filter(|r| r.narration.contains(GATEWAY_NARRATION_MARKER))
        .collect();
    rows.sort_by_key(|r| (r.value_date, r.id));

    let mut row_used = vec![false; rows.len()];
    let mut batch_row: Vec<Option<(usize, BatchMatchMethod)>> = vec![None; batches.len()];

    // Pass A: the UTR is the gateway's own payout reference, so it decides on its own.
    let mut by_ref: HashMap<&str, Vec<usize>> = HashMap::new();
    for (ri, row) in rows.iter().enumerate() {
        if let Some(r) = row.ref_no.as_deref() {
            by_ref.entry(r).or_default().push(ri);
        }
    }
    for (bi, batch) in batches.iter().enumerate() {
        let Some(utr) = batch.utr else { continue };
        let free = by_ref
            .get(utr)
            .and_then(|ids| ids.iter().copied().find(|&ri| !row_used[ri]));
        if let Some(ri) = free {
            row_used[ri] = true;
            batch_row[bi] = Some((ri, BatchMatchMethod::Utr));
        }
    }

    // Rows without a UTR are the only ones the fallbacks may use: a row that carries a UTR
    // matching no batch is unexplained money, not a candidate.
    let in_window = |batch: &Batch, row: &BankRow| {
        row.ref_no.is_none()
            && row.value_date >= batch.settled_on
            && row.value_date <= batch.settled_on + Days::new(tol.window_days as u64)
    };

    // Pass B: exact amount inside the window; nearest date, then lowest id, wins.
    for (bi, batch) in batches.iter().enumerate() {
        if batch_row[bi].is_some() {
            continue;
        }
        let best = rows
            .iter()
            .enumerate()
            .filter(|&(ri, row)| {
                !row_used[ri] && in_window(batch, row) && row.amount_paise == batch.net_paise
            })
            .min_by_key(|&(_, row)| ((row.value_date - batch.settled_on).num_days(), row.id))
            .map(|(ri, _)| ri);
        if let Some(ri) = best {
            row_used[ri] = true;
            batch_row[bi] = Some((ri, BatchMatchMethod::AmountWindow));
        }
    }

    // Stage 4 (many-to-one) runs before pass C: all exact evidence is used before any
    // approximate evidence. A sweep is exact to the paisa, so it claims its batches first;
    // otherwise a sweep member within 1% of a short-paid single credit makes that credit
    // look ambiguous to pass C, and a batch_mismatch turns into missing_payout + orphan
    // (J-010).
    let notes = match_many_to_one(
        &batches,
        &rows,
        &mut row_used,
        &mut batch_row,
        &in_window,
        out,
    );

    // Pass C: amount within tolerance, accepted only when the pairing is unambiguous from
    // both sides. Anything ambiguous stays unmatched and is reported, never guessed.
    let mut candidates: Vec<Vec<usize>> = vec![Vec::new(); batches.len()];
    let mut row_candidates: HashMap<usize, usize> = HashMap::new();
    for (bi, batch) in batches.iter().enumerate() {
        if batch_row[bi].is_some() {
            continue;
        }
        let limit = tol.batch_tolerance(batch.net_paise);
        for (ri, row) in rows.iter().enumerate() {
            if !row_used[ri]
                && in_window(batch, row)
                && row.amount_paise.signum() == batch.net_paise.signum()
                && (row.amount_paise - batch.net_paise).abs() <= limit
            {
                candidates[bi].push(ri);
                *row_candidates.entry(ri).or_default() += 1;
            }
        }
    }
    for (bi, cands) in candidates.iter().enumerate() {
        if let [ri] = cands[..]
            && row_candidates[&ri] == 1
        {
            row_used[ri] = true;
            batch_row[bi] = Some((ri, BatchMatchMethod::AmountTolerance));
        }
    }

    // Results.
    for (bi, batch) in batches.iter().enumerate() {
        let Some((ri, method)) = batch_row[bi] else {
            out.counts.batches_unmatched += 1;
            let mut e = Exception::new(
                ExceptionKind::MissingPayout,
                batch.settlement_id,
                batch.settled_on,
                batch.net_paise.abs(),
                format!(
                    "batch net {} settled on {} has no bank movement",
                    rupees(batch.net_paise),
                    batch.settled_on
                ),
            );
            e.settlement_id = Some(batch.settlement_id.to_owned());
            exceptions.push(e);
            continue;
        };
        let row = rows[ri];
        out.counts.batches_matched += 1;
        out.batch_matches.push(BatchMatch {
            settlement_id: batch.settlement_id.to_owned(),
            bank_transaction_id: row.id,
            method,
            batch_net_paise: batch.net_paise,
            bank_amount_paise: row.amount_paise,
        });
        // A many-to-one match is exact by construction: the row equals the sum of its batches.
        let diff = if method.is_many_to_one() {
            0
        } else {
            row.amount_paise - batch.net_paise
        };
        if diff != 0 {
            let mut e = Exception::new(
                ExceptionKind::BatchMismatch,
                batch.settlement_id,
                batch.settled_on,
                diff.abs(),
                format!(
                    "bank {}: {} for batch net {}",
                    if diff > 0 { "over-paid" } else { "under-paid" },
                    rupees(row.amount_paise),
                    rupees(batch.net_paise)
                ),
            );
            e.settlement_id = Some(batch.settlement_id.to_owned());
            set_bank_refs(&mut e, row);
            exceptions.push(e);
        }
    }

    for (ri, row) in rows.iter().enumerate() {
        if row_used[ri] {
            continue;
        }
        out.counts.bank_rows_unmatched += 1;
        let mut detail = format!(
            "gateway {} of {} on {} matches no settlement batch",
            if row.amount_paise > 0 {
                "credit"
            } else {
                "debit"
            },
            rupees(row.amount_paise.abs()),
            row.value_date
        );
        if let Some(note) = notes.get(&ri) {
            detail.push_str(note);
        }
        let mut e = Exception::new(
            ExceptionKind::OrphanBankCredit,
            &hex(&row.fingerprint),
            row.value_date,
            row.amount_paise.abs(),
            detail,
        );
        set_bank_refs(&mut e, row);
        exceptions.push(e);
    }
}

/// Stage 4: a bank row with no UTR that pays several batches at once (a "sweep").
///
/// Rows are taken in (value_date, id) order and each one only sees batches no earlier row
/// has taken, so the result can depend on that order; DOCUMENTATION §7.3 explains why that
/// is acceptable. For each leftover no-UTR row, the candidates are the leftover batches in
/// its window with the same sign:
/// 1. day total: if the candidates of exactly one settlement day (at least two batches)
///    add up to the row, it pays that whole day;
/// 2. subset-sum: otherwise, if there are at most `MAX_SUBSET_CANDIDATES`, it pays the
///    subset that adds up to it, but only if exactly one subset does.
///
/// Returns a note per row that was looked at and left unmatched for a reason a reviewer
/// should see (too many candidates, or more than one answer).
fn match_many_to_one(
    batches: &[Batch],
    rows: &[&BankRow],
    row_used: &mut [bool],
    batch_row: &mut [Option<(usize, BatchMatchMethod)>],
    in_window: &impl Fn(&Batch, &BankRow) -> bool,
    out: &mut Output,
) -> HashMap<usize, String> {
    let mut notes = HashMap::new();
    for (ri, row) in rows.iter().enumerate() {
        if row_used[ri] || row.ref_no.is_some() || row.amount_paise == 0 {
            continue;
        }
        // `batches` is sorted by (settled_on, settlement_id), so candidates are too.
        let candidates: Vec<usize> = (0..batches.len())
            .filter(|&bi| {
                batch_row[bi].is_none()
                    && in_window(&batches[bi], row)
                    && batches[bi].net_paise.signum() == row.amount_paise.signum()
            })
            .collect();
        if candidates.len() < 2 {
            continue;
        }

        // 1. Day totals.
        let mut by_day: BTreeMap<NaiveDate, (i64, Vec<usize>)> = BTreeMap::new();
        for &bi in &candidates {
            let day = by_day.entry(batches[bi].settled_on).or_default();
            day.0 += batches[bi].net_paise;
            day.1.push(bi);
        }
        let mut full_days = by_day
            .into_values()
            .filter(|(sum, members)| members.len() >= 2 && *sum == row.amount_paise);
        if let (Some((_, members)), None) = (full_days.next(), full_days.next()) {
            assign(
                &members,
                ri,
                BatchMatchMethod::DayTotal,
                row_used,
                batch_row,
            );
            continue;
        }

        // 2. Subset-sum over all candidates in the window.
        if candidates.len() > MAX_SUBSET_CANDIDATES {
            out.counts.subset_cap_exceeded += 1;
            notes.insert(
                ri,
                format!(
                    " (many-to-one search skipped: {} candidate batches, limit {MAX_SUBSET_CANDIDATES})",
                    candidates.len()
                ),
            );
            continue;
        }
        let amounts: Vec<i64> = candidates.iter().map(|&bi| batches[bi].net_paise).collect();
        match find_unique_subset(&amounts, row.amount_paise) {
            SubsetSearch::Unique(mask) => {
                let members: Vec<usize> = candidates
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| mask & (1 << i) != 0)
                    .map(|(_, &bi)| bi)
                    .collect();
                assign(
                    &members,
                    ri,
                    BatchMatchMethod::SubsetSum,
                    row_used,
                    batch_row,
                );
            }
            SubsetSearch::Ambiguous => {
                out.counts.subset_ambiguous += 1;
                notes.insert(
                    ri,
                    format!(
                        " (more than one set of the {} candidate batches adds up to it)",
                        candidates.len()
                    ),
                );
            }
            SubsetSearch::NoSolution => {}
        }
    }
    notes
}

fn assign(
    members: &[usize],
    ri: usize,
    method: BatchMatchMethod,
    row_used: &mut [bool],
    batch_row: &mut [Option<(usize, BatchMatchMethod)>],
) {
    row_used[ri] = true;
    for &bi in members {
        batch_row[bi] = Some((ri, method));
    }
}

fn set_bank_refs(e: &mut Exception, row: &BankRow) {
    e.bank_transaction_id = Some(row.id);
    e.bank_ref = row.ref_no.clone();
    e.bank_date = Some(row.value_date);
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, TimeZone, Utc};

    use super::*;
    use crate::recon::model::{BankRow, Order, SettlementLine, TxnType};

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, d).unwrap()
    }

    /// A small world built step by step: each helper adds rows that agree with each other
    /// unless a test changes them on purpose.
    #[derive(Default)]
    struct World {
        orders: Vec<Order>,
        lines: Vec<SettlementLine>,
        bank: Vec<BankRow>,
    }

    impl World {
        fn order(&mut self, n: i64, amount: i64, method: &str, on: u32) -> usize {
            self.orders.push(Order {
                id: n,
                order_id: format!("ORD-{n}"),
                business_date: day(on),
                amount_paise: amount,
                payment_method: method.into(),
                payment_id: format!("pay_{n}"),
                refunded_paise: 0,
            });
            self.orders.len() - 1
        }

        /// The payment line for order `n`, with the contract fee, in batch `setl_<settled>`.
        fn pay(&mut self, n: i64, gross: i64, method: &str, settled: u32) -> usize {
            let (fee, gst) = fee_for(gross, mdr_bps(method).unwrap());
            self.lines.push(SettlementLine {
                id: 1000 + self.lines.len() as i64,
                txn_id: format!("pay_{n}"),
                txn_type: TxnType::Payment,
                payment_id: format!("pay_{n}"),
                order_ref: format!("ORD-{n}"),
                settlement_id: format!("setl_{settled}"),
                settlement_utr: Some(format!("UTR{settled}")),
                settled_on: day(settled),
                txn_at: Utc.with_ymd_and_hms(2026, 11, 1, 10, 0, 0).unwrap()
                    + chrono::Duration::seconds(n),
                method: method.into(),
                gross_paise: gross,
                fee_paise: fee,
                gst_paise: gst,
                net_paise: gross - fee - gst,
            });
            self.lines.len() - 1
        }

        fn refund(&mut self, n: i64, txn: &str, amount: i64, settled: u32, minute: i64) {
            self.lines.push(SettlementLine {
                id: 1000 + self.lines.len() as i64,
                txn_id: txn.into(),
                txn_type: TxnType::Refund,
                payment_id: format!("pay_{n}"),
                order_ref: format!("ORD-{n}"),
                settlement_id: format!("setl_{settled}"),
                settlement_utr: Some(format!("UTR{settled}")),
                settled_on: day(settled),
                txn_at: Utc.with_ymd_and_hms(2026, 11, 2, 10, 0, 0).unwrap()
                    + chrono::Duration::minutes(minute),
                method: "upi".into(),
                gross_paise: -amount,
                fee_paise: 0,
                gst_paise: 0,
                net_paise: -amount,
            });
        }

        fn bank(&mut self, on: u32, reference: Option<&str>, amount: i64, narration: &str) {
            let id = 5000 + self.bank.len() as i64;
            self.bank.push(BankRow {
                id,
                value_date: day(on),
                narration: narration.into(),
                ref_no: reference.map(Into::into),
                amount_paise: amount,
                fingerprint: [id as u8; 32],
            });
        }

        /// Order `n` paid by UPI (no fee, so net = gross) on its own batch `sid`.
        fn batch(&mut self, n: i64, net: i64, settled: u32, sid: &str) {
            self.order(n, net, "upi", settled - 1);
            let l = self.pay(n, net, "upi", settled);
            self.lines[l].settlement_id = sid.into();
            self.lines[l].settlement_utr = Some(format!("UTR-{sid}"));
        }

        /// One gateway bank row per batch, equal to its net, carrying the batch UTR.
        fn pay_out_all_batches(&mut self) {
            let mut nets: BTreeMap<(NaiveDate, String), (i64, Option<String>)> = BTreeMap::new();
            for l in &self.lines {
                let e = nets
                    .entry((l.settled_on, l.settlement_id.clone()))
                    .or_insert((0, l.settlement_utr.clone()));
                e.0 += l.net_paise;
            }
            for ((on, _), (net, utr)) in nets {
                self.bank.push(BankRow {
                    id: 5000 + self.bank.len() as i64,
                    value_date: on,
                    narration: "NEFT CR-DEMOPG PAYMENTS PVT LTD".into(),
                    ref_no: utr,
                    amount_paise: net,
                    fingerprint: [self.bank.len() as u8; 32],
                });
            }
        }

        fn run(&self, as_of: u32) -> Output {
            reconcile(
                &Input {
                    as_of: day(as_of),
                    orders: self.orders.clone(),
                    lines: self.lines.clone(),
                    bank_rows: self.bank.clone(),
                    payables: Vec::new(),
                },
                &Tolerances::default(),
            )
        }
    }

    fn kinds(out: &Output) -> Vec<(ExceptionKind, String, i64)> {
        out.exceptions
            .iter()
            .map(|e| (e.kind, e.key.clone(), e.delta_paise))
            .collect()
    }

    const GATEWAY: &str = "NEFT CR-DEMOPG PAYMENTS PVT LTD";

    #[test]
    fn clean_data_matches_everything_and_raises_nothing() {
        let mut w = World::default();
        w.order(1, 149_900, "card", 2);
        w.pay(1, 149_900, "card", 4);
        w.order(2, 50_000, "upi", 2);
        w.pay(2, 50_000, "upi", 3);
        w.pay_out_all_batches();
        let out = w.run(10);
        assert_eq!(kinds(&out), vec![]);
        assert_eq!(out.counts.orders_matched, 2);
        assert_eq!(out.counts.batches_matched, 2);
        assert_eq!(out.counts.bank_rows_unmatched, 0);
        assert!(
            out.batch_matches
                .iter()
                .all(|m| m.method == BatchMatchMethod::Utr)
        );
    }

    #[test]
    fn missing_settlement_only_once_overdue() {
        let mut w = World::default();
        w.order(1, 10_000, "upi", 5);
        // Day 5 + T+3 = day 8: not yet overdue on day 7, overdue on day 8.
        assert_eq!(kinds(&w.run(7)), vec![]);
        assert_eq!(w.run(7).counts.orders_unmatched, 1);
        assert_eq!(
            kinds(&w.run(8)),
            vec![(
                ExceptionKind::MissingSettlement,
                "missing_settlement:pay_1".into(),
                10_000
            )]
        );
    }

    #[test]
    fn partial_payment_reports_the_shortfall() {
        let mut w = World::default();
        w.order(1, 73_300, "upi", 2);
        w.pay(1, 61_600, "upi", 3);
        w.pay_out_all_batches();
        assert_eq!(
            kinds(&w.run(10)),
            vec![(
                ExceptionKind::PartialPayment,
                "partial_payment:pay_1".into(),
                11_700
            )]
        );
    }

    #[test]
    fn delayed_settlement_is_beyond_t_plus_3() {
        let mut w = World::default();
        w.order(1, 10_000, "upi", 2);
        w.pay(1, 10_000, "upi", 5); // T+3: fine
        w.order(2, 10_000, "upi", 2);
        w.pay(2, 10_000, "upi", 6); // T+4: delayed
        w.pay_out_all_batches();
        let out = w.run(10);
        assert_eq!(
            kinds(&out),
            vec![(
                ExceptionKind::DelayedSettlement,
                "delayed_settlement:pay_2".into(),
                0
            )]
        );
        assert_eq!(out.exceptions[0].detail, "settled T+4, limit T+3");
    }

    #[test]
    fn excess_fee_ignores_a_one_paisa_difference() {
        let mut w = World::default();
        w.order(1, 149_900, "card", 2);
        let one = w.pay(1, 149_900, "card", 4);
        w.lines[one].gst_paise += 1; // within tolerance
        w.lines[one].net_paise -= 1;
        w.order(2, 149_900, "card", 2);
        let two = w.pay(2, 149_900, "card", 4);
        // Charged 333 bps instead of 200: fee 4,992, GST 899 (expected 2,998 + 540).
        w.lines[two].fee_paise = 4_992;
        w.lines[two].gst_paise = 899;
        w.lines[two].net_paise = 149_900 - 4_992 - 899;
        w.pay_out_all_batches();
        assert_eq!(
            kinds(&w.run(10)),
            vec![(ExceptionKind::ExcessFee, "excess_fee:pay_2".into(), 2_353)]
        );
    }

    #[test]
    fn a_second_identical_refund_is_a_duplicate() {
        let mut w = World::default();
        let o = w.order(1, 100_000, "upi", 2);
        w.orders[o].refunded_paise = 40_000;
        w.pay(1, 100_000, "upi", 3);
        w.refund(1, "rfnd_a", 40_000, 4, 0);
        w.refund(1, "rfnd_b", 40_000, 5, 30); // same refund again, later
        w.pay_out_all_batches();
        assert_eq!(
            kinds(&w.run(10)),
            vec![(
                ExceptionKind::DuplicateRefund,
                "duplicate_refund:rfnd_b".into(),
                40_000
            )]
        );
    }

    #[test]
    fn payment_line_without_an_order_is_unknown() {
        let mut w = World::default();
        w.pay(9, 10_000, "upi", 3);
        w.pay_out_all_batches();
        assert_eq!(
            kinds(&w.run(10)),
            vec![(
                ExceptionKind::UnknownSettlementLine,
                "unknown_settlement_line:pay_9".into(),
                10_000
            )]
        );
    }

    #[test]
    fn order_ref_is_the_fallback_when_payment_ids_differ() {
        let mut w = World::default();
        let o = w.order(1, 10_000, "upi", 2);
        w.orders[o].payment_id = "pay_other".into();
        w.pay(1, 10_000, "upi", 3);
        w.pay_out_all_batches();
        let out = w.run(10);
        assert_eq!(kinds(&out), vec![]);
        assert_eq!(out.order_matches[0].method, OrderMatchMethod::OrderRef);
    }

    #[test]
    fn utr_match_with_a_different_amount_is_a_batch_mismatch() {
        let mut w = World::default();
        w.order(1, 2_547_628, "upi", 2);
        w.pay(1, 2_547_628, "upi", 3);
        w.bank(3, Some("UTR3"), 2_537_052, GATEWAY); // under-paid by 10,576
        let out = w.run(10);
        assert_eq!(
            kinds(&out),
            vec![(
                ExceptionKind::BatchMismatch,
                "batch_mismatch:setl_3".into(),
                10_576
            )]
        );
        assert_eq!(out.exceptions[0].bank_ref.as_deref(), Some("UTR3"));
    }

    #[test]
    fn no_utr_exact_amount_inside_the_window_matches() {
        let mut w = World::default();
        w.order(1, 10_000, "upi", 2);
        w.pay(1, 10_000, "upi", 3);
        w.bank(5, None, 10_000, GATEWAY); // settled_on + 2: last day of the window
        let out = w.run(10);
        assert_eq!(kinds(&out), vec![]);
        assert_eq!(out.batch_matches[0].method, BatchMatchMethod::AmountWindow);
    }

    #[test]
    fn no_utr_outside_the_window_is_a_missing_payout_and_an_orphan() {
        let mut w = World::default();
        w.order(1, 10_000, "upi", 2);
        w.pay(1, 10_000, "upi", 3);
        w.bank(6, None, 10_000, GATEWAY); // settled_on + 3: outside
        let found: Vec<_> = kinds(&w.run(10)).into_iter().map(|k| k.0).collect();
        assert_eq!(
            found,
            vec![
                ExceptionKind::MissingPayout,
                ExceptionKind::OrphanBankCredit
            ]
        );
    }

    #[test]
    fn no_utr_within_tolerance_matches_only_when_unique() {
        let mut w = World::default();
        w.order(1, 56_300, "upi", 2);
        w.pay(1, 56_300, "upi", 3);
        w.bank(3, None, 56_129, GATEWAY); // 171 short; tolerance is ₹5.63
        let out = w.run(10);
        assert_eq!(
            kinds(&out),
            vec![(
                ExceptionKind::BatchMismatch,
                "batch_mismatch:setl_3".into(),
                171
            )]
        );
        assert_eq!(
            out.batch_matches[0].method,
            BatchMatchMethod::AmountTolerance
        );

        // A second batch the same day that the same bank row would also fit: ambiguous,
        // so neither batch is matched.
        w.order(2, 56_250, "upi", 2);
        let l = w.pay(2, 56_250, "upi", 3);
        w.lines[l].settlement_id = "setl_3b".into();
        w.lines[l].settlement_utr = Some("UTR3b".into());
        let found: Vec<_> = kinds(&w.run(10)).into_iter().map(|k| k.0).collect();
        assert_eq!(
            found,
            vec![
                ExceptionKind::MissingPayout,
                ExceptionKind::MissingPayout,
                ExceptionKind::OrphanBankCredit
            ]
        );
    }

    #[test]
    fn a_row_with_an_unknown_utr_is_never_used_by_the_fallbacks() {
        let mut w = World::default();
        w.order(1, 10_000, "upi", 2);
        let l = w.pay(1, 10_000, "upi", 3);
        w.lines[l].settlement_utr = None;
        w.bank(3, Some("UTR-NOBODY"), 10_000, GATEWAY);
        let found: Vec<_> = kinds(&w.run(10)).into_iter().map(|k| k.0).collect();
        assert_eq!(
            found,
            vec![
                ExceptionKind::MissingPayout,
                ExceptionKind::OrphanBankCredit
            ]
        );
    }

    #[test]
    fn refund_only_batch_matches_the_recovery_debit_and_noise_is_ignored() {
        let mut w = World::default();
        let o = w.order(1, 50_000, "upi", 2);
        w.orders[o].refunded_paise = 50_000;
        w.pay(1, 50_000, "upi", 3);
        w.refund(1, "rfnd_a", 50_000, 6, 0);
        w.pay_out_all_batches(); // day 6 batch nets to -50,000: a debit
        w.bank(
            7,
            Some("N309"),
            -4_500_000,
            "NEFT DR-SHREE TRADERS RENT NOV",
        );
        let out = w.run(10);
        assert_eq!(kinds(&out), vec![]);
        assert_eq!(out.counts.batches_matched, 2);
        assert!(
            out.batch_matches
                .iter()
                .any(|m| m.bank_amount_paise == -50_000)
        );
    }

    fn methods(out: &Output) -> Vec<(String, BatchMatchMethod, i64)> {
        out.batch_matches
            .iter()
            .map(|m| (m.settlement_id.clone(), m.method, m.bank_amount_paise))
            .collect()
    }

    #[test]
    fn a_sweep_of_one_whole_day_matches_by_day_total() {
        let mut w = World::default();
        w.batch(1, 10_000, 4, "setl_4a");
        w.batch(2, 20_000, 4, "setl_4b");
        w.batch(3, 30_000, 4, "setl_4c");
        w.bank(5, None, 60_000, GATEWAY);
        let out = w.run(10);
        assert_eq!(kinds(&out), vec![]);
        let day_total = BatchMatchMethod::DayTotal;
        assert_eq!(
            methods(&out),
            vec![
                ("setl_4a".into(), day_total, 60_000),
                ("setl_4b".into(), day_total, 60_000),
                ("setl_4c".into(), day_total, 60_000),
            ]
        );
        assert_eq!(out.counts.batches_matched, 3);
        assert_eq!(out.counts.bank_rows_unmatched, 0);
    }

    #[test]
    fn a_sweep_of_three_out_of_five_batches_matches_by_subset_sum() {
        let mut w = World::default();
        w.batch(1, 11_000, 3, "setl_3a");
        w.batch(2, 23_000, 3, "setl_3b");
        w.batch(3, 37_000, 4, "setl_4a");
        w.batch(4, 41_000, 4, "setl_4b");
        w.batch(5, 59_000, 4, "setl_4c");
        // 11,000 + 37,000 + 59,000 is the only subset that adds up to 1,07,000.
        w.bank(5, None, 107_000, GATEWAY);
        let out = w.run(10);
        let subset = BatchMatchMethod::SubsetSum;
        assert_eq!(
            methods(&out),
            vec![
                ("setl_3a".into(), subset, 107_000),
                ("setl_4a".into(), subset, 107_000),
                ("setl_4c".into(), subset, 107_000),
            ]
        );
        // The two batches it didn't pay are still missing; the row itself is explained.
        assert_eq!(
            kinds(&out),
            vec![
                (
                    ExceptionKind::MissingPayout,
                    "missing_payout:setl_3b".into(),
                    23_000
                ),
                (
                    ExceptionKind::MissingPayout,
                    "missing_payout:setl_4b".into(),
                    41_000
                ),
            ]
        );
    }

    #[test]
    fn two_subsets_that_fit_leave_everything_unmatched() {
        let mut w = World::default();
        // Both days add up to 5,00,000 (and so do 1 + 4 and 2 + 3 across days).
        w.batch(1, 100_000, 3, "setl_3a");
        w.batch(2, 400_000, 3, "setl_3b");
        w.batch(3, 200_000, 4, "setl_4a");
        w.batch(4, 300_000, 4, "setl_4b");
        w.bank(5, None, 500_000, GATEWAY);
        let out = w.run(10);
        assert!(out.batch_matches.is_empty());
        assert_eq!(out.counts.subset_ambiguous, 1);
        let orphan = out
            .exceptions
            .iter()
            .find(|e| e.kind == ExceptionKind::OrphanBankCredit)
            .unwrap();
        assert!(
            orphan
                .detail
                .contains("more than one set of the 4 candidate batches")
        );
        assert_eq!(out.counts.batches_unmatched, 4);
    }

    #[test]
    fn over_the_cap_only_a_day_total_can_match() {
        let mut w = World::default();
        let n = MAX_SUBSET_CANDIDATES as i64 + 1;
        for i in 1..=n {
            w.batch(i, 1_000 * i, 3, &format!("setl_3_{i:02}"));
        }
        let day_sum = (1..=n).map(|i| 1_000 * i).sum::<i64>();

        // A row equal to the day total is still matched: no subset search needed.
        w.bank(4, None, day_sum, GATEWAY);
        let out = w.run(10);
        assert_eq!(out.counts.batches_matched, n as usize);
        assert_eq!(out.counts.subset_cap_exceeded, 0);

        // Any other sum would need the subset search over 31 candidates: skipped.
        w.bank.clear();
        w.bank(4, None, 50_500, GATEWAY); // equal to no single batch, nor within 1% of one
        let out = w.run(10);
        assert!(out.batch_matches.is_empty());
        assert_eq!(out.counts.subset_cap_exceeded, 1);
        assert!(
            out.exceptions
                .iter()
                .any(|e| e.kind == ExceptionKind::OrphanBankCredit
                    && e.detail.contains("31 candidate batches, limit 30"))
        );
    }

    #[test]
    fn a_sweep_and_an_orphan_on_the_same_day() {
        let mut w = World::default();
        w.batch(1, 15_000, 3, "setl_3a");
        w.batch(2, 25_000, 3, "setl_3b");
        w.bank(4, None, 12_345, GATEWAY); // orphan, looked at first (lower id)
        w.bank(4, None, 40_000, GATEWAY); // pays both batches
        let out = w.run(10);
        assert_eq!(
            methods(&out),
            vec![
                ("setl_3a".into(), BatchMatchMethod::DayTotal, 40_000),
                ("setl_3b".into(), BatchMatchMethod::DayTotal, 40_000),
            ]
        );
        let found: Vec<_> = kinds(&out).into_iter().map(|k| (k.0, k.2)).collect();
        assert_eq!(found, vec![(ExceptionKind::OrphanBankCredit, 12_345)]);
        assert_eq!(out.counts.subset_ambiguous, 0);
    }

    /// J-010, from the sweep-heavy eval: `setl_3b` is within 1% of the short-paid single
    /// credit, but a later sweep really pays it. Stage 4 must claim it before pass C looks,
    /// or the single credit has two candidates and its mismatch is never reported.
    #[test]
    fn a_sweep_member_does_not_make_a_short_payment_ambiguous() {
        let mut w = World::default();
        w.batch(1, 2_620_286, 2, "setl_2c");
        w.batch(2, 2_538_056, 3, "setl_3a");
        w.batch(3, 2_565_071, 3, "setl_3b"); // within 1% of the row below
        w.batch(4, 2_700_667, 4, "setl_4c");
        w.bank(3, None, 2_539_557, GATEWAY); // pays setl_3a, 15.01 too much
        w.bank(4, None, 7_886_024, GATEWAY); // sweep: setl_2c + setl_3b + setl_4c
        let out = w.run(10);
        let subset = BatchMatchMethod::SubsetSum;
        assert_eq!(
            methods(&out),
            vec![
                ("setl_2c".into(), subset, 7_886_024),
                (
                    "setl_3a".into(),
                    BatchMatchMethod::AmountTolerance,
                    2_539_557
                ),
                ("setl_3b".into(), subset, 7_886_024),
                ("setl_4c".into(), subset, 7_886_024),
            ]
        );
        assert_eq!(
            kinds(&out),
            vec![(
                ExceptionKind::BatchMismatch,
                "batch_mismatch:setl_3a".into(),
                1_501
            )]
        );
    }

    #[test]
    fn output_does_not_depend_on_input_order() {
        let mut w = World::default();
        for n in 1..=6 {
            w.order(n, 10_000 * n, "card", 2);
            w.pay(n, 10_000 * n, "card", 4);
        }
        w.order(7, 5_000, "upi", 1); // missing
        w.pay_out_all_batches();
        w.bank(4, None, 777_700, GATEWAY); // orphan
        let first = w.run(10);
        w.orders.reverse();
        w.lines.reverse();
        w.bank.reverse();
        let second = w.run(10);
        assert_eq!(first.exceptions, second.exceptions);
        assert_eq!(first.batch_matches, second.batch_matches);
        let mut a = first.order_matches.clone();
        let mut b = second.order_matches.clone();
        a.sort_by_key(|m| m.order_id);
        b.sort_by_key(|m| m.order_id);
        assert_eq!(a, b);
    }
}
