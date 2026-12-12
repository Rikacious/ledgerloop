//! Reconciliation runs in Postgres: load a consistent snapshot, run the pure matcher on a
//! blocking thread, write the results. No HTTP here: `POST /recon-runs` calls [`run`]
//! directly and the `reconcile` background job (`crate::jobs`) calls it with its job id.
//!
//! Flow:
//! 1. Load all four inputs in one `REPEATABLE READ, READ ONLY` transaction, so orders,
//!    settlement lines, bank rows and payables come from the same snapshot even if an import
//!    or a `POST /payables` commits meanwhile.
//! 2. Record the run as `running`.
//! 3. `reconcile` in `spawn_blocking` (CPU-bound; it must not stall the async runtime).
//! 4. One transaction: matches and exceptions in UNNEST batches, counts, status
//!    `succeeded`. If step 3 or 4 fails, the run is marked `failed` with the error.

use std::collections::BTreeMap;
use std::time::Instant;

use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};

use super::model::{
    BankRow, BatchMatch, Exception, ExceptionKind, Input, Order, OrderMatch, Output, PayableMatch,
    PayableRow, SettlementLine, TxnType,
};
use super::reconcile;
use super::rules::Tolerances;
use crate::importer::INSERT_BATCH_ROWS;

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("{0}")]
    Invalid(String),
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("matcher task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

/// Exceptions of one kind in a run.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct KindTotal {
    pub count: i64,
    /// Sum of `delta_paise`: the ₹ at stake for this kind.
    pub delta_paise: i64,
}

#[derive(Debug, Serialize)]
pub struct RunSummary {
    pub id: i64,
    /// The background job that produced this run; `None` for `POST /recon-runs`.
    pub job_id: Option<i64>,
    pub status: String,
    pub as_of: NaiveDate,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub elapsed_ms: Option<i64>,
    pub error: Option<String>,
    pub orders_matched: i32,
    pub orders_unmatched: i32,
    pub batches_matched: i32,
    pub batches_unmatched: i32,
    pub bank_rows_unmatched: i32,
    pub subset_cap_exceeded: i32,
    pub subset_ambiguous: i32,
    pub payables_matched: i32,
    pub payables_unmatched: i32,
    pub exceptions_total: i32,
    /// Keyed by kind name; kinds with no exceptions are left out.
    pub exceptions_by_kind: BTreeMap<String, KindTotal>,
}

#[derive(sqlx::FromRow)]
struct RunRecord {
    id: i64,
    job_id: Option<i64>,
    status: String,
    as_of: NaiveDate,
    started_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
    elapsed_ms: Option<i64>,
    error: Option<String>,
    orders_matched: i32,
    orders_unmatched: i32,
    batches_matched: i32,
    batches_unmatched: i32,
    bank_rows_unmatched: i32,
    subset_cap_exceeded: i32,
    subset_ambiguous: i32,
    payables_matched: i32,
    payables_unmatched: i32,
    exceptions_total: i32,
}

/// One stored exception, as the API returns it.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct StoredException {
    pub id: i64,
    pub kind: String,
    pub severity: String,
    pub delta_paise: i64,
    pub exception_key: String,
    pub order_ref: Option<String>,
    pub payment_id: Option<String>,
    pub txn_id: Option<String>,
    pub settlement_id: Option<String>,
    pub bank_transaction_id: Option<i64>,
    pub bank_ref: Option<String>,
    pub bank_date: Option<NaiveDate>,
    /// Stage 5 kinds: the payable concerned.
    pub payable_id: Option<i64>,
    /// Null only for runs made before the column existed.
    pub business_date: Option<NaiveDate>,
    pub detail: String,
    /// Workflow status of this exception's key (`open` if never changed), §7.5.
    pub status: String,
    pub assignee: Option<String>,
}

/// Columns of [`StoredException`], joined with the key's current workflow state. Used by
/// every query that returns exceptions, so they all agree on what "status" means.
macro_rules! exception_select {
    () => {
        "SELECT e.id, e.kind, e.severity, e.delta_paise, e.exception_key, e.order_ref,
                e.payment_id, e.txn_id, e.settlement_id, e.bank_transaction_id, e.bank_ref,
                e.bank_date, e.payable_id, e.business_date, e.detail,
                coalesce(s.status, 'open') AS status, s.assignee
         FROM exceptions e
         LEFT JOIN exception_states s ON s.exception_key = e.exception_key "
    };
}
pub(crate) use exception_select;

/// Filters for [`list_exceptions`].
#[derive(Debug, Default)]
pub struct ExceptionFilter {
    pub kind: Option<ExceptionKind>,
    /// Workflow statuses (`open`, `in_review`, `resolved`, `ignored`); any of them matches.
    pub statuses: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
pub struct ExceptionPage {
    pub run_id: i64,
    pub exceptions: Vec<StoredException>,
    /// Pass as `after_id` to get the next page; `null` on the last page.
    pub next_after_id: Option<i64>,
}

/// Start, compute and store a run. `as_of` defaults to the latest bank value date.
pub async fn run(
    pool: &PgPool,
    as_of: Option<NaiveDate>,
    job_id: Option<i64>,
) -> Result<RunSummary, RunError> {
    let started = Instant::now();
    let input = load_input(pool, as_of).await?;
    let load_ms = millis(started);

    let run_id: i64 =
        sqlx::query_scalar("INSERT INTO recon_runs (as_of, job_id) VALUES ($1, $2) RETURNING id")
            .bind(input.as_of)
            .bind(job_id)
            .fetch_one(pool)
            .await?;

    if let Err(e) = compute_and_store(pool, run_id, input, started, load_ms).await {
        // Best effort: the original error matters more than a failure to record it.
        let recorded = sqlx::query(
            "UPDATE recon_runs SET status = 'failed', finished_at = clock_timestamp(), error = $2
             WHERE id = $1 AND status = 'running'",
        )
        .bind(run_id)
        .bind(e.to_string())
        .execute(pool)
        .await;
        if let Err(db) = recorded {
            tracing::error!(run_id, error = %db, "could not mark run as failed");
        }
        return Err(e);
    }
    get_run(pool, run_id)
        .await?
        .ok_or_else(|| RunError::Invalid(format!("run {run_id} vanished")))
}

async fn compute_and_store(
    pool: &PgPool,
    run_id: i64,
    input: Input,
    started: Instant,
    load_ms: i64,
) -> Result<(), RunError> {
    let matching = Instant::now();
    let output =
        tokio::task::spawn_blocking(move || reconcile(&input, &Tolerances::default())).await?;
    let match_ms = millis(matching);

    let writing = Instant::now();
    let mut tx = pool.begin().await?;
    insert_order_matches(&mut tx, run_id, &output.order_matches).await?;
    insert_batch_matches(&mut tx, run_id, &output.batch_matches).await?;
    insert_payable_matches(&mut tx, run_id, &output.payable_matches).await?;
    insert_exceptions(&mut tx, run_id, &output.exceptions).await?;

    let elapsed_ms = millis(started);
    let c = &output.counts;
    // clock_timestamp(), not now(): now() is the transaction's start time, which would
    // record when the write began rather than when the run finished.
    let updated = sqlx::query(
        "UPDATE recon_runs
         SET status = 'succeeded', finished_at = clock_timestamp(), elapsed_ms = $2,
             orders_matched = $3, orders_unmatched = $4, batches_matched = $5,
             batches_unmatched = $6, bank_rows_unmatched = $7, exceptions_total = $8,
             subset_cap_exceeded = $9, subset_ambiguous = $10, payables_matched = $11,
             payables_unmatched = $12
         WHERE id = $1 AND status = 'running'",
    )
    .bind(run_id)
    .bind(elapsed_ms)
    .bind(count(c.orders_matched)?)
    .bind(count(c.orders_unmatched)?)
    .bind(count(c.batches_matched)?)
    .bind(count(c.batches_unmatched)?)
    .bind(count(c.bank_rows_unmatched)?)
    .bind(count(output.exceptions.len())?)
    .bind(count(c.subset_cap_exceeded)?)
    .bind(count(c.subset_ambiguous)?)
    .bind(count(c.payables_matched)?)
    .bind(count(c.payables_unmatched)?)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        // Another worker took over this run's job and marked the run abandoned while this
        // one was still computing (see `abandon_runs`). Its results must not be committed.
        return Err(RunError::Invalid(format!(
            "run {run_id} is no longer running (abandoned); results discarded"
        )));
    }
    tx.commit().await?;
    let write_ms = millis(writing);

    log_run(
        run_id,
        &output,
        [load_ms, match_ms, write_ms],
        millis(started),
    );
    Ok(())
}

/// Logs the outcome with a per-phase time split (load, match, write), the first thing to
/// look at when a run is slow.
fn log_run(run_id: i64, output: &Output, [load_ms, match_ms, write_ms]: [i64; 3], total_ms: i64) {
    tracing::info!(
        run_id,
        orders_matched = output.counts.orders_matched,
        batches_matched = output.counts.batches_matched,
        exceptions = output.exceptions.len(),
        load_ms,
        match_ms,
        write_ms,
        total_ms,
        "reconciliation run completed"
    );
}

fn millis(since: Instant) -> i64 {
    i64::try_from(since.elapsed().as_millis()).unwrap_or(i64::MAX)
}

fn count(n: usize) -> Result<i32, RunError> {
    i32::try_from(n).map_err(|_| RunError::Invalid("count does not fit in INTEGER".into()))
}

// ---------------------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct LineRecord {
    id: i64,
    txn_id: String,
    txn_type: String,
    payment_id: String,
    order_ref: String,
    settlement_id: String,
    settlement_utr: Option<String>,
    settled_on: NaiveDate,
    txn_at: DateTime<Utc>,
    method: String,
    gross_paise: i64,
    fee_paise: i64,
    gst_paise: i64,
    net_paise: i64,
}

#[derive(sqlx::FromRow)]
struct BankRecord {
    id: i64,
    value_date: NaiveDate,
    narration: String,
    ref_no: Option<String>,
    amount_paise: i64,
    row_fingerprint: Vec<u8>,
}

#[derive(sqlx::FromRow)]
struct PayableRecord {
    id: i64,
    supplier_gstin: String,
    supplier_name: String,
    invoice_no: String,
    invoice_date: NaiveDate,
    financial_year: String,
    total_paise: i64,
    taxable_paise: Option<i64>,
}

async fn load_input(pool: &PgPool, as_of: Option<NaiveDate>) -> Result<Input, RunError> {
    let mut tx = pool.begin().await?;
    // Must be the first statement of the transaction.
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;

    let orders = sqlx::query_as::<_, (i64, String, NaiveDate, i64, String, String, i64)>(
        "SELECT id, order_id, business_date, amount_paise, payment_method, payment_id,
                refunded_paise
         FROM orders",
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(
        |(
            id,
            order_id,
            business_date,
            amount_paise,
            payment_method,
            payment_id,
            refunded_paise,
        )| {
            Order {
                id,
                order_id,
                business_date,
                amount_paise,
                payment_method,
                payment_id,
                refunded_paise,
            }
        },
    )
    .collect();

    let lines = sqlx::query_as::<_, LineRecord>(
        "SELECT id, txn_id, txn_type, payment_id, order_ref, settlement_id, settlement_utr,
                settled_on, txn_at, method, gross_paise, fee_paise, gst_paise, net_paise
         FROM settlement_lines",
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|r| SettlementLine {
        id: r.id,
        txn_id: r.txn_id,
        // The schema's CHECK allows only these two values.
        txn_type: if r.txn_type == "refund" {
            TxnType::Refund
        } else {
            TxnType::Payment
        },
        payment_id: r.payment_id,
        order_ref: r.order_ref,
        settlement_id: r.settlement_id,
        settlement_utr: r.settlement_utr,
        settled_on: r.settled_on,
        txn_at: r.txn_at,
        method: r.method,
        gross_paise: r.gross_paise,
        fee_paise: r.fee_paise,
        gst_paise: r.gst_paise,
        net_paise: r.net_paise,
    })
    .collect();

    let bank_rows = sqlx::query_as::<_, BankRecord>(
        "SELECT id, value_date, narration, ref_no, credit_paise - debit_paise AS amount_paise,
                row_fingerprint
         FROM bank_transactions",
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|r| BankRow {
        id: r.id,
        value_date: r.value_date,
        narration: r.narration,
        ref_no: r.ref_no,
        amount_paise: r.amount_paise,
        // The schema guarantees 32 bytes.
        fingerprint: r.row_fingerprint.try_into().unwrap_or([0; 32]),
    })
    .collect::<Vec<_>>();

    let payables = sqlx::query_as::<_, PayableRecord>(
        "SELECT id, supplier_gstin, supplier_name, invoice_no, invoice_date, financial_year,
                total_paise, taxable_paise
         FROM payables",
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|r| PayableRow {
        id: r.id,
        supplier_gstin: r.supplier_gstin,
        supplier_name: r.supplier_name,
        invoice_no: r.invoice_no,
        invoice_date: r.invoice_date,
        financial_year: r.financial_year,
        total_paise: r.total_paise,
        taxable_paise: r.taxable_paise,
    })
    .collect();

    let as_of = match as_of {
        Some(day) => day,
        None => default_as_of(&mut tx).await?,
    };
    tx.commit().await?;

    Ok(Input {
        as_of,
        orders,
        lines,
        bank_rows,
        payables,
    })
}

/// The latest day the data covers: the last bank value date, else the last settlement day,
/// else today in IST.
async fn default_as_of(tx: &mut Tx<'_>) -> Result<NaiveDate, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT coalesce(
             (SELECT max(value_date) FROM bank_transactions),
             (SELECT max(settled_on) FROM settlement_lines),
             (now() AT TIME ZONE 'Asia/Kolkata')::date)",
    )
    .fetch_one(&mut **tx)
    .await
}

// ---------------------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------------------

type Tx<'a> = Transaction<'a, Postgres>;

async fn insert_order_matches(
    tx: &mut Tx<'_>,
    run_id: i64,
    matches: &[OrderMatch],
) -> Result<(), sqlx::Error> {
    for chunk in matches.chunks(INSERT_BATCH_ROWS) {
        sqlx::query(
            "INSERT INTO order_settlement_matches (run_id, order_id, settlement_line_id, method)
             SELECT $1, u.* FROM UNNEST($2::int8[], $3::int8[], $4::text[]) AS u",
        )
        .bind(run_id)
        .bind(chunk.iter().map(|m| m.order_id).collect::<Vec<_>>())
        .bind(
            chunk
                .iter()
                .map(|m| m.settlement_line_id)
                .collect::<Vec<_>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|m| match m.method {
                    super::model::OrderMatchMethod::PaymentId => "payment_id",
                    super::model::OrderMatchMethod::OrderRef => "order_ref",
                })
                .collect::<Vec<_>>(),
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn insert_batch_matches(
    tx: &mut Tx<'_>,
    run_id: i64,
    matches: &[BatchMatch],
) -> Result<(), sqlx::Error> {
    for chunk in matches.chunks(INSERT_BATCH_ROWS) {
        sqlx::query(
            "INSERT INTO batch_bank_matches (run_id, settlement_id, bank_transaction_id, method,
                 batch_net_paise, bank_amount_paise)
             SELECT $1, u.*
             FROM UNNEST($2::text[], $3::int8[], $4::text[], $5::int8[], $6::int8[]) AS u",
        )
        .bind(run_id)
        .bind(
            chunk
                .iter()
                .map(|m| m.settlement_id.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|m| m.bank_transaction_id)
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|m| m.method.as_str()).collect::<Vec<_>>())
        .bind(chunk.iter().map(|m| m.batch_net_paise).collect::<Vec<_>>())
        .bind(
            chunk
                .iter()
                .map(|m| m.bank_amount_paise)
                .collect::<Vec<_>>(),
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn insert_payable_matches(
    tx: &mut Tx<'_>,
    run_id: i64,
    matches: &[PayableMatch],
) -> Result<(), sqlx::Error> {
    for chunk in matches.chunks(INSERT_BATCH_ROWS) {
        sqlx::query(
            "INSERT INTO payable_matches (run_id, payable_id, bank_transaction_id, method,
                 paid_paise, tds_rate_bp)
             SELECT $1, u.*
             FROM UNNEST($2::int8[], $3::int8[], $4::text[], $5::int8[], $6::int4[]) AS u",
        )
        .bind(run_id)
        .bind(chunk.iter().map(|m| m.payable_id).collect::<Vec<_>>())
        .bind(
            chunk
                .iter()
                .map(|m| m.bank_transaction_id)
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|m| m.method.as_str()).collect::<Vec<_>>())
        .bind(chunk.iter().map(|m| m.paid_paise).collect::<Vec<_>>())
        .bind(
            chunk
                .iter()
                // The rates are the four of `TDS_RATES_BP`, so they fit an INTEGER.
                .map(|m| m.tds_rate_bp.map(|bp| bp as i32))
                .collect::<Vec<_>>(),
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn insert_exceptions(
    tx: &mut Tx<'_>,
    run_id: i64,
    exceptions: &[Exception],
) -> Result<(), sqlx::Error> {
    for chunk in exceptions.chunks(INSERT_BATCH_ROWS) {
        let text = |f: fn(&Exception) -> &Option<String>| {
            chunk.iter().map(|e| f(e).as_deref()).collect::<Vec<_>>()
        };
        sqlx::query(
            "INSERT INTO exceptions (run_id, kind, severity, delta_paise, exception_key,
                 order_ref, payment_id, txn_id, settlement_id, bank_transaction_id, bank_ref,
                 bank_date, detail, business_date, payable_id)
             SELECT $1, u.*
             FROM UNNEST($2::text[], $3::text[], $4::int8[], $5::text[], $6::text[],
                         $7::text[], $8::text[], $9::text[], $10::int8[], $11::text[],
                         $12::date[], $13::text[], $14::date[], $15::int8[]) AS u",
        )
        .bind(run_id)
        .bind(chunk.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>())
        .bind(
            chunk
                .iter()
                .map(|e| e.severity.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|e| e.delta_paise).collect::<Vec<_>>())
        .bind(chunk.iter().map(|e| e.key.as_str()).collect::<Vec<_>>())
        .bind(text(|e| &e.order_ref))
        .bind(text(|e| &e.payment_id))
        .bind(text(|e| &e.txn_id))
        .bind(text(|e| &e.settlement_id))
        .bind(
            chunk
                .iter()
                .map(|e| e.bank_transaction_id)
                .collect::<Vec<_>>(),
        )
        .bind(text(|e| &e.bank_ref))
        .bind(chunk.iter().map(|e| e.bank_date).collect::<Vec<_>>())
        .bind(chunk.iter().map(|e| e.detail.as_str()).collect::<Vec<_>>())
        .bind(chunk.iter().map(|e| e.business_date).collect::<Vec<_>>())
        .bind(chunk.iter().map(|e| e.payable_id).collect::<Vec<_>>())
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Crash recovery: marks the runs a job left `running` as failed. A worker calls this when
/// it claims a job, before starting a new run: if an earlier attempt's worker died (or lost
/// its lease), its run would otherwise stay `running` forever. Returns how many were marked.
pub async fn abandon_runs(pool: &PgPool, job_id: i64) -> Result<u64, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE recon_runs
         SET status = 'failed', finished_at = clock_timestamp(),
             error = 'abandoned: the job''s lease expired before the run finished'
         WHERE job_id = $1 AND status = 'running'",
    )
    .bind(job_id)
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}

// ---------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------

/// The newest succeeded run: what the workflow and report endpoints use when no `run_id`
/// is given.
pub async fn latest_succeeded_run(pool: &PgPool) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT max(id) FROM recon_runs WHERE status = 'succeeded'")
        .fetch_one(pool)
        .await
}

pub async fn get_run(pool: &PgPool, id: i64) -> Result<Option<RunSummary>, sqlx::Error> {
    let record: Option<RunRecord> = sqlx::query_as(
        "SELECT id, job_id, status, as_of, started_at, finished_at, elapsed_ms, error, orders_matched,
                orders_unmatched, batches_matched, batches_unmatched, bank_rows_unmatched,
                subset_cap_exceeded, subset_ambiguous, payables_matched, payables_unmatched,
                exceptions_total
         FROM recon_runs WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let Some(r) = record else {
        return Ok(None);
    };

    let by_kind: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT kind, count(*), coalesce(sum(delta_paise), 0)::int8
         FROM exceptions WHERE run_id = $1 GROUP BY kind",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;

    Ok(Some(RunSummary {
        id: r.id,
        job_id: r.job_id,
        status: r.status,
        as_of: r.as_of,
        started_at: r.started_at,
        finished_at: r.finished_at,
        elapsed_ms: r.elapsed_ms,
        error: r.error,
        orders_matched: r.orders_matched,
        orders_unmatched: r.orders_unmatched,
        batches_matched: r.batches_matched,
        batches_unmatched: r.batches_unmatched,
        bank_rows_unmatched: r.bank_rows_unmatched,
        subset_cap_exceeded: r.subset_cap_exceeded,
        subset_ambiguous: r.subset_ambiguous,
        payables_matched: r.payables_matched,
        payables_unmatched: r.payables_unmatched,
        exceptions_total: r.exceptions_total,
        exceptions_by_kind: by_kind
            .into_iter()
            .map(|(kind, count, delta_paise)| (kind, KindTotal { count, delta_paise }))
            .collect(),
    }))
}

/// One run in `GET /recon-runs`: the run's own counts, without the per-kind exception totals
/// (those need a query per run; `GET /recon-runs/{id}` has them).
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct RunBrief {
    pub id: i64,
    pub job_id: Option<i64>,
    pub status: String,
    pub as_of: NaiveDate,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub elapsed_ms: Option<i64>,
    pub error: Option<String>,
    pub orders_matched: i32,
    pub orders_unmatched: i32,
    pub batches_matched: i32,
    pub batches_unmatched: i32,
    pub payables_matched: i32,
    pub payables_unmatched: i32,
    pub exceptions_total: i32,
}

/// One page of `GET /recon-runs`, newest first.
#[derive(Debug, Serialize)]
pub struct RunPage {
    pub items: Vec<RunBrief>,
    /// Pass as `before_id` to get the next (older) page; `null` on the last page.
    pub next_before_id: Option<i64>,
}

/// `GET /recon-runs`: newest first, keyset on `id < before_id`, every status (a failed run
/// is worth seeing). Fetches one extra row to know whether there is a next page.
pub async fn list_runs(
    pool: &PgPool,
    before_id: Option<i64>,
    limit: i64,
) -> Result<RunPage, sqlx::Error> {
    let mut items: Vec<RunBrief> = sqlx::query_as(
        "SELECT id, job_id, status, as_of, started_at, finished_at, elapsed_ms, error,
                orders_matched, orders_unmatched, batches_matched, batches_unmatched,
                payables_matched, payables_unmatched, exceptions_total
         FROM recon_runs WHERE ($1::int8 IS NULL OR id < $1) ORDER BY id DESC LIMIT $2",
    )
    .bind(before_id)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;
    let page = usize::try_from(limit).unwrap_or(0);
    let more = items.len() > page;
    items.truncate(page);
    let next_before_id = if more {
        items.last().map(|r| r.id)
    } else {
        None
    };
    Ok(RunPage {
        items,
        next_before_id,
    })
}

/// One page of a run's exceptions in id order (keyset pagination: `id > after_id`), so
/// pages stay stable and cheap however deep the client goes. `None` if the run doesn't exist.
pub async fn list_exceptions(
    pool: &PgPool,
    run_id: i64,
    filter: &ExceptionFilter,
    after_id: i64,
    limit: i64,
) -> Result<Option<ExceptionPage>, sqlx::Error> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM recon_runs WHERE id = $1)")
        .bind(run_id)
        .fetch_one(pool)
        .await?;
    if !exists {
        return Ok(None);
    }

    // One extra row tells us whether another page follows.
    let mut exceptions: Vec<StoredException> = sqlx::query_as(concat!(
        exception_select!(),
        "WHERE e.run_id = $1 AND e.id > $2 AND ($3::text IS NULL OR e.kind = $3)
           AND ($4::text[] IS NULL OR coalesce(s.status, 'open') = ANY($4))
         ORDER BY e.id
         LIMIT $5"
    ))
    .bind(run_id)
    .bind(after_id)
    .bind(filter.kind.map(ExceptionKind::as_str))
    .bind(filter.statuses.as_deref())
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;

    let more = exceptions.len() as i64 > limit;
    exceptions.truncate(usize::try_from(limit).unwrap_or(0));
    let next_after_id = if more {
        exceptions.last().map(|e| e.id)
    } else {
        None
    };
    Ok(Some(ExceptionPage {
        run_id,
        exceptions,
        next_after_id,
    }))
}
