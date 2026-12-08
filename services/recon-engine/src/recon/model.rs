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

#[derive(Debug, Clone)]
pub struct Input {
    /// The IST business day the run judges "overdue" against (see DOCUMENTATION §7.2).
    pub as_of: NaiveDate,
    pub orders: Vec<Order>,
    pub lines: Vec<SettlementLine>,
    pub bank_rows: Vec<BankRow>,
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
}

impl ExceptionKind {
    pub const ALL: [ExceptionKind; 9] = [
        Self::MissingSettlement,
        Self::PartialPayment,
        Self::ExcessFee,
        Self::DelayedSettlement,
        Self::DuplicateRefund,
        Self::BatchMismatch,
        Self::OrphanBankCredit,
        Self::UnknownSettlementLine,
        Self::MissingPayout,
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
    /// money with no explanation (orphan credits, missing payouts); low otherwise.
    pub fn for_exception(kind: ExceptionKind, delta_paise: i64) -> Self {
        const HIGH_FROM_PAISE: i64 = 10_000 * 100;
        const MEDIUM_FROM_PAISE: i64 = 500 * 100;
        if delta_paise >= HIGH_FROM_PAISE {
            Self::High
        } else if delta_paise >= MEDIUM_FROM_PAISE
            || matches!(
                kind,
                ExceptionKind::OrphanBankCredit | ExceptionKind::MissingPayout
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
    /// The IST day the problem belongs to, for daily reporting (DOCUMENTATION §7.5): the
    /// order's business day for order-level kinds, the line's or batch's `settled_on` for
    /// settlement-side kinds, the bank value date for orphan credits.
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
}

#[derive(Debug, Clone, Default)]
pub struct Output {
    pub order_matches: Vec<OrderMatch>,
    pub batch_matches: Vec<BatchMatch>,
    /// Sorted by key, so the same input always gives the same output.
    pub exceptions: Vec<Exception>,
    pub counts: Counts,
}
