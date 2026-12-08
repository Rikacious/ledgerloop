//! Matcher input and output. Plain data: no database types, so the matcher can be tested
//! (and property-tested) without Postgres.

use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

/// An imported order. `id` is the database row id (`orders.id`).
#[derive(Debug, Clone)]
pub struct Order {
    pub id: i64,
    pub order_id: String,
    pub business_date: NaiveDate,
    pub amount_paise: i64,
    pub payment_method: String,
    pub payment_id: String,
    pub refunded_paise: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnType {
    Payment,
    Refund,
}

/// A gateway settlement line. `id` is `settlement_lines.id`.
#[derive(Debug, Clone)]
pub struct SettlementLine {
    pub id: i64,
    pub txn_id: String,
    pub txn_type: TxnType,
    pub payment_id: String,
    pub order_ref: String,
    pub settlement_id: String,
    pub settlement_utr: Option<String>,
    pub settled_on: NaiveDate,
    pub txn_at: DateTime<Utc>,
    pub method: String,
    pub gross_paise: i64,
    pub fee_paise: i64,
    pub gst_paise: i64,
    pub net_paise: i64,
}

/// A bank statement row. `id` is `bank_transactions.id`.
#[derive(Debug, Clone)]
pub struct BankRow {
    pub id: i64,
    pub value_date: NaiveDate,
    pub narration: String,
    pub ref_no: Option<String>,
    /// Signed: credit − debit.
    pub amount_paise: i64,
    pub fingerprint: [u8; 32],
}

/// An approved payable (`payables.id`), received from invoice-extractor.
#[derive(Debug, Clone)]
pub struct PayableRow {
    pub id: i64,
    pub supplier_gstin: String,
    pub supplier_name: String,
    pub invoice_no: String,
    pub invoice_date: NaiveDate,
    pub financial_year: String,
    pub total_paise: i64,
    /// Needed only by the TDS rule; `None` for payables sent before it was added.
    pub taxable_paise: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Input {
    /// The IST business day the run judges "overdue" against (see DOCUMENTATION §7.2).
    pub as_of: NaiveDate,
    pub orders: Vec<Order>,
    pub lines: Vec<SettlementLine>,
    pub bank_rows: Vec<BankRow>,
    pub payables: Vec<PayableRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderMatchMethod {
    PaymentId,
    OrderRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchMatchMethod {
    Utr,
    AmountWindow,
    AmountTolerance,
    /// Stage 4: one bank credit pays every leftover batch of one settlement day.
    DayTotal,
    /// Stage 4: one bank credit pays the only subset of leftover batches that adds up to it.
    SubsetSum,
}

impl BatchMatchMethod {
    /// The name used in the database and the API.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Utr => "utr",
            Self::AmountWindow => "amount_window",
            Self::AmountTolerance => "amount_tolerance",
            Self::DayTotal => "day_total",
            Self::SubsetSum => "subset_sum",
        }
    }

    /// True for the Stage 4 methods, where one bank row pays several batches.
    pub fn is_many_to_one(self) -> bool {
        matches!(self, Self::DayTotal | Self::SubsetSum)
    }
}

/// Stage 5 (DOCUMENTATION §7.10): how a payable was paired with a bank debit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PayableMatchMethod {
    /// The narration names the supplier and the invoice number.
    Reference,
    /// The narration names the supplier; the debit is the exact total.
    Amount,
    /// The narration names the supplier; the debit is the total net of TDS at one rate.
    Tds,
    /// One debit pays the only subset of the supplier's open payables that adds up to it.
    Combined,
}

impl PayableMatchMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Amount => "amount",
            Self::Tds => "tds",
            Self::Combined => "combined",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayableMatch {
    pub payable_id: i64,
    pub bank_transaction_id: i64,
    pub method: PayableMatchMethod,
    /// The whole debit, positive. For a combined payment, the sum of all its payables.
    pub paid_paise: i64,
    /// The TDS rate the payment is net of, in basis points, if any.
    pub tds_rate_bp: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderMatch {
    pub order_id: i64,
    pub settlement_line_id: i64,
    pub method: OrderMatchMethod,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchMatch {
    pub settlement_id: String,
    pub bank_transaction_id: i64,
    pub method: BatchMatchMethod,
    pub batch_net_paise: i64,
    /// The whole bank row's amount; for a many-to-one match, the sum of all its batches.
    pub bank_amount_paise: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionKind {
    MissingSettlement,
    PartialPayment,
    ExcessFee,
    DelayedSettlement,
    DuplicateRefund,
    BatchMismatch,
    OrphanBankCredit,
    /// A settlement line with no order behind it. Not injected by the generator.
    UnknownSettlementLine,
    /// A settlement batch with no bank movement. Not injected by the generator.
    MissingPayout,
    /// Stage 5: a payable unpaid past its due date (`PAYABLE_DUE_DAYS`).
    OverduePayable,
    /// Stage 5: a debit that names the invoice but pays a different amount, not explained by
    /// TDS. The direction (short or over) is in `detail`.
    PaymentMismatch,
    /// Stage 5: a second debit for a payable that is already paid.
    DuplicatePayment,
    /// Stage 5: a debit to a known supplier that pays none of its payables.
    UnexplainedDebit,
}

impl ExceptionKind {
    pub const ALL: [ExceptionKind; 13] = [
        Self::MissingSettlement,
        Self::PartialPayment,
        Self::ExcessFee,
        Self::DelayedSettlement,
        Self::DuplicateRefund,
        Self::BatchMismatch,
        Self::OrphanBankCredit,
        Self::UnknownSettlementLine,
        Self::MissingPayout,
        Self::OverduePayable,
        Self::PaymentMismatch,
        Self::DuplicatePayment,
        Self::UnexplainedDebit,
    ];

    /// The name used in the database, the API and `ground_truth.csv`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingSettlement => "missing_settlement",
            Self::PartialPayment => "partial_payment",
            Self::ExcessFee => "excess_fee",
            Self::DelayedSettlement => "delayed_settlement",
            Self::DuplicateRefund => "duplicate_refund",
            Self::BatchMismatch => "batch_mismatch",
            Self::OrphanBankCredit => "orphan_bank_credit",
            Self::UnknownSettlementLine => "unknown_settlement_line",
            Self::MissingPayout => "missing_payout",
            Self::OverduePayable => "overdue_payable",
            Self::PaymentMismatch => "payment_mismatch",
            Self::DuplicatePayment => "duplicate_payment",
            Self::UnexplainedDebit => "unexplained_debit",
        }
    }
}

impl std::str::FromStr for ExceptionKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|k| k.as_str() == s)
            .ok_or_else(|| format!("unknown exception kind {s:?}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Medium,
    High,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// DOCUMENTATION §7.5: high from ₹10,000 at stake; medium from ₹500, and always for
    /// money with no explanation (orphan credits, missing payouts, unexplained debits); low
    /// otherwise.
    pub fn for_exception(kind: ExceptionKind, delta_paise: i64) -> Self {
        const HIGH_FROM_PAISE: i64 = 10_000 * 100;
        const MEDIUM_FROM_PAISE: i64 = 500 * 100;
        if delta_paise >= HIGH_FROM_PAISE {
            Self::High
        } else if delta_paise >= MEDIUM_FROM_PAISE
            || matches!(
                kind,
                ExceptionKind::OrphanBankCredit
                    | ExceptionKind::MissingPayout
                    | ExceptionKind::UnexplainedDebit
            )
        {
            Self::Medium
        } else {
            Self::Low
        }
    }
}

/// One problem found by a run. References are the business ids from the files, whichever
/// apply to the kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exception {
    pub kind: ExceptionKind,
    pub severity: Severity,
    /// ₹ at stake in paise, never negative; the direction is in `detail`.
    pub delta_paise: i64,
    /// Stable across runs: `<kind>:<entity>`.
    pub key: String,
    pub order_ref: Option<String>,
    pub payment_id: Option<String>,
    pub txn_id: Option<String>,
    pub settlement_id: Option<String>,
    pub bank_transaction_id: Option<i64>,
    pub bank_ref: Option<String>,
    pub bank_date: Option<NaiveDate>,
    /// Stage 5 kinds: the payable concerned (`payables.id`).
    pub payable_id: Option<i64>,
    /// The IST day the problem belongs to, for daily reporting (DOCUMENTATION §7.5): the
    /// order's business day for order-level kinds, the line's or batch's `settled_on` for
    /// settlement-side kinds, the bank value date for orphan credits and debits, the due
    /// date for overdue payables.
    pub business_date: NaiveDate,
    pub detail: String,
}

impl Exception {
    /// An exception with no references yet; callers fill in the ones that apply.
    pub(crate) fn new(
        kind: ExceptionKind,
        entity: &str,
        business_date: NaiveDate,
        delta_paise: i64,
        detail: String,
    ) -> Self {
        debug_assert!(delta_paise >= 0, "{kind:?} {entity}: negative delta");
        Self {
            kind,
            business_date,
            severity: Severity::for_exception(kind, delta_paise),
            delta_paise,
            key: format!("{}:{entity}", kind.as_str()),
            order_ref: None,
            payment_id: None,
            txn_id: None,
            settlement_id: None,
            bank_transaction_id: None,
            bank_ref: None,
            bank_date: None,
            payable_id: None,
            detail,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub orders_matched: usize,
    pub orders_unmatched: usize,
    pub batches_matched: usize,
    pub batches_unmatched: usize,
    pub bank_rows_unmatched: usize,
    /// Stage 4: rows left unmatched because more batches were in their window than the
    /// subset search allows (`MAX_SUBSET_CANDIDATES`).
    pub subset_cap_exceeded: usize,
    /// Stage 4: rows left unmatched because two or more subsets added up to them.
    pub subset_ambiguous: usize,
    /// Stage 5: payables paired with a debit (one combined debit counts each payable).
    pub payables_matched: usize,
    pub payables_unmatched: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Output {
    pub order_matches: Vec<OrderMatch>,
    pub batch_matches: Vec<BatchMatch>,
    pub payable_matches: Vec<PayableMatch>,
    /// Sorted by key, so the same input always gives the same output.
    pub exceptions: Vec<Exception>,
    pub counts: Counts,
}
