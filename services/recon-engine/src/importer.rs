//! Import a file: hash it, parse it, and store it idempotently. No HTTP here, so the same
//! logic can run from a background job later (week 3).
//!
//! Idempotency, in two layers:
//! 1. File: `UNIQUE (kind, file_sha256)`. The same bytes again return the original import
//!    with `duplicate_file: true` and create nothing.
//! 2. Row: each table's natural key is the `ON CONFLICT` target, so rows already stored
//!    (e.g. from an overlapping export) are counted as `rows_duplicate`, not inserted twice.
//!
//! Flow: hash -> look up by hash (cheap; avoids re-parsing a re-upload) -> parse on a blocking
//! thread -> one transaction: claim the hash, insert rows in UNNEST batches, insert row
//! errors, record counts -> commit. Parsing happens before the transaction opens, so the
//! transaction only holds locks while writing.

use std::time::Instant;

use axum::body::Bytes;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};

use crate::ingest::bank::BankRow;
use crate::ingest::orders::OrderRow;
use crate::ingest::settlements::SettlementRow;
use crate::ingest::{self, FileError, ImportKind, Parsed, RowError};

/// Rows per INSERT statement. Each batch binds one array per column, so there are only
/// ~10 parameters per statement whatever the batch size.
pub const INSERT_BATCH_ROWS: usize = 5_000;
/// Row errors returned inline in an import response; the rest via `GET /imports/{id}`.
pub const RESPONSE_ERROR_LIMIT: i64 = 100;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{0}")]
    Invalid(String),
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("parser task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

pub struct NewImport {
    pub kind: ImportKind,
    pub file_name: String,
    pub account_ref: Option<String>,
    pub bytes: Bytes,
}

#[derive(Debug, Serialize)]
pub struct ImportSummary {
    pub id: i64,
    pub kind: String,
    pub file_name: String,
    pub account_ref: Option<String>,
    /// True when these exact bytes were imported before; nothing new was stored.
    pub duplicate_file: bool,
    pub rows_total: i32,
    pub rows_inserted: i32,
    pub rows_duplicate: i32,
    pub rows_rejected: i32,
    pub elapsed_ms: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub errors: Vec<RowError>,
    /// True when `errors` holds fewer entries than `rows_rejected`.
    pub errors_truncated: bool,
}

#[derive(sqlx::FromRow)]
struct ImportRecord {
    id: i64,
    kind: String,
    file_name: String,
    account_ref: Option<String>,
    rows_total: i32,
    rows_inserted: i32,
    rows_duplicate: i32,
    rows_rejected: i32,
    elapsed_ms: Option<i64>,
    created_at: DateTime<Utc>,
}

/// The `imports` columns read into [`ImportRecord`]. A macro rather than a `const` so it can
/// go into `concat!`: sqlx 0.9 only accepts `&'static str` SQL (a guard against building
/// queries from runtime strings), and `concat!` keeps every query a compile-time literal.
macro_rules! record_columns {
    () => {
        "id, kind, file_name, account_ref, rows_total, rows_inserted, \
         rows_duplicate, rows_rejected, elapsed_ms, created_at"
    };
}

enum ParsedFile {
    Orders(Parsed<OrderRow>),
    Settlements(Parsed<SettlementRow>),
    Bank(Parsed<BankRow>),
}

impl ParsedFile {
    fn total(&self) -> usize {
        match self {
            Self::Orders(p) => p.total(),
            Self::Settlements(p) => p.total(),
            Self::Bank(p) => p.total(),
        }
    }

    fn errors(&self) -> &[RowError] {
        match self {
            Self::Orders(p) => &p.errors,
            Self::Settlements(p) => &p.errors,
            Self::Bank(p) => &p.errors,
        }
    }
}

pub async fn import_file(pool: &PgPool, new: NewImport) -> Result<ImportSummary, ImportError> {
    let started = Instant::now();
    match (new.kind, new.account_ref.as_deref()) {
        (ImportKind::Bank, None) => {
            return Err(ImportError::Invalid(
                "account_ref is required for bank statements".into(),
            ));
        }
        (ImportKind::Bank, Some(_)) | (_, None) => {}
        (kind, Some(_)) => {
            return Err(ImportError::Invalid(format!(
                "account_ref is only allowed for bank statements, not {kind}"
            )));
        }
    }
    let sha256: [u8; 32] = Sha256::digest(&new.bytes).into();

    if let Some(existing) = find_by_hash(pool, new.kind, &sha256).await? {
        return summary_of(pool, existing, true).await;
    }

    // CSV parsing is CPU-bound: keep it off the async worker threads.
    let (kind, bytes, account) = (new.kind, new.bytes.clone(), new.account_ref.clone());
    let parsed = tokio::task::spawn_blocking(move || -> Result<ParsedFile, FileError> {
        Ok(match kind {
            ImportKind::Orders => ParsedFile::Orders(ingest::orders::parse(&bytes)?),
            ImportKind::Settlements => ParsedFile::Settlements(ingest::settlements::parse(&bytes)?),
            ImportKind::Bank => ParsedFile::Bank(ingest::bank::parse(
                &bytes,
                account.as_deref().unwrap_or(""),
            )?),
        })
    })
    .await??;

    let mut tx = pool.begin().await?;
    let claimed: Option<i64> = sqlx::query_scalar(
        "INSERT INTO imports (kind, file_name, file_sha256, account_ref)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (kind, file_sha256) DO NOTHING
         RETURNING id",
    )
    .bind(new.kind.as_str())
    .bind(&new.file_name)
    .bind(&sha256[..])
    .bind(new.account_ref.as_deref())
    .fetch_optional(&mut *tx)
    .await?;

    let Some(import_id) = claimed else {
        // A concurrent upload of the same file committed between our lookup and our insert
        // (the unique key made us wait for it). Report that import instead.
        tx.rollback().await?;
        let existing = find_by_hash(pool, new.kind, &sha256)
            .await?
            .ok_or_else(|| {
                ImportError::Invalid("a concurrent import of this file failed; retry".into())
            })?;
        return summary_of(pool, existing, true).await;
    };

    let inserted = match &parsed {
        ParsedFile::Orders(p) => insert_orders(&mut tx, import_id, &p.rows).await?,
        ParsedFile::Settlements(p) => insert_settlements(&mut tx, import_id, &p.rows).await?,
        ParsedFile::Bank(p) => {
            let account = new.account_ref.as_deref().unwrap_or("");
            insert_bank(&mut tx, import_id, account, &p.rows).await?
        }
    };
    let errors = parsed.errors();
    insert_errors(&mut tx, import_id, errors).await?;

    let total = count(parsed.total())?;
    let rejected = count(errors.len())?;
    let inserted = count(inserted)?;
    let duplicate = total - rejected - inserted;
    let elapsed_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);

    let record: ImportRecord = sqlx::query_as(concat!(
        "UPDATE imports
         SET rows_total = $2, rows_inserted = $3, rows_duplicate = $4, rows_rejected = $5,
             elapsed_ms = $6
         WHERE id = $1
         RETURNING ",
        record_columns!()
    ))
    .bind(import_id)
    .bind(total)
    .bind(inserted)
    .bind(duplicate)
    .bind(rejected)
    .bind(elapsed_ms)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;

    tracing::info!(
        import_id,
        kind = %new.kind,
        total,
        inserted,
        duplicate,
        rejected,
        elapsed_ms,
        "import completed"
    );

    let shown = usize::try_from(RESPONSE_ERROR_LIMIT).unwrap_or(usize::MAX);
    Ok(build_summary(
        record,
        false,
        errors.iter().take(shown).cloned().collect(),
    ))
}

/// `GET /imports/{id}`: the import's counts and up to `error_limit` row errors.
pub async fn get_import(
    pool: &PgPool,
    id: i64,
    error_limit: i64,
) -> Result<Option<ImportSummary>, sqlx::Error> {
    let record: Option<ImportRecord> = sqlx::query_as(concat!(
        "SELECT ",
        record_columns!(),
        " FROM imports WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let Some(record) = record else {
        return Ok(None);
    };
    let errors = load_errors(pool, id, error_limit).await?;
    Ok(Some(build_summary(record, false, errors)))
}

async fn find_by_hash(
    pool: &PgPool,
    kind: ImportKind,
    sha256: &[u8; 32],
) -> Result<Option<ImportRecord>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT ",
        record_columns!(),
        " FROM imports WHERE kind = $1 AND file_sha256 = $2"
    ))
    .bind(kind.as_str())
    .bind(&sha256[..])
    .fetch_optional(pool)
    .await
}

async fn summary_of(
    pool: &PgPool,
    record: ImportRecord,
    duplicate_file: bool,
) -> Result<ImportSummary, ImportError> {
    let errors = load_errors(pool, record.id, RESPONSE_ERROR_LIMIT).await?;
    Ok(build_summary(record, duplicate_file, errors))
}

async fn load_errors(pool: &PgPool, id: i64, limit: i64) -> Result<Vec<RowError>, sqlx::Error> {
    let rows: Vec<(i32, String, String)> = sqlx::query_as(
        "SELECT line_no, raw_line, reason FROM import_errors
         WHERE import_id = $1 ORDER BY line_no LIMIT $2",
    )
    .bind(id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(line_no, raw_line, reason)| RowError {
            line_no: u32::try_from(line_no).unwrap_or(0),
            raw_line,
            reason,
        })
        .collect())
}

fn build_summary(r: ImportRecord, duplicate_file: bool, errors: Vec<RowError>) -> ImportSummary {
    let errors_truncated = errors.len() < usize::try_from(r.rows_rejected).unwrap_or(0);
    ImportSummary {
        id: r.id,
        kind: r.kind,
        file_name: r.file_name,
        account_ref: r.account_ref,
        duplicate_file,
        rows_total: r.rows_total,
        // A re-upload stores nothing new, so report 0 inserted for *this* request.
        rows_inserted: if duplicate_file { 0 } else { r.rows_inserted },
        rows_duplicate: r.rows_duplicate,
        rows_rejected: r.rows_rejected,
        elapsed_ms: r.elapsed_ms,
        created_at: r.created_at,
        errors,
        errors_truncated,
    }
}

fn count(n: usize) -> Result<i32, ImportError> {
    i32::try_from(n).map_err(|_| ImportError::Invalid("file has too many rows".into()))
}

type Tx<'a> = Transaction<'a, Postgres>;

async fn insert_orders(
    tx: &mut Tx<'_>,
    import_id: i64,
    rows: &[OrderRow],
) -> Result<usize, sqlx::Error> {
    let mut inserted = 0;
    for chunk in rows.chunks(INSERT_BATCH_ROWS) {
        let result = sqlx::query(
            "INSERT INTO orders (order_id, created_at, business_date, customer_ref, amount_paise,
                 payment_method, payment_id, status, refunded_paise, import_id)
             SELECT u.*, $10
             FROM UNNEST($1::text[], $2::timestamptz[], $3::date[], $4::text[], $5::int8[],
                         $6::text[], $7::text[], $8::text[], $9::int8[]) AS u
             ON CONFLICT (order_id) DO NOTHING",
        )
        .bind(
            chunk
                .iter()
                .map(|r| r.order_id.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|r| r.created_at).collect::<Vec<_>>())
        .bind(
            chunk
                .iter()
                .map(|r| r.business_date)
                .collect::<Vec<NaiveDate>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|r| r.customer_ref.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|r| r.amount_paise).collect::<Vec<_>>())
        .bind(
            chunk
                .iter()
                .map(|r| r.payment_method.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|r| r.payment_id.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|r| r.status.as_str()).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.refunded_paise).collect::<Vec<_>>())
        .bind(import_id)
        .execute(&mut **tx)
        .await?;
        inserted += result.rows_affected() as usize;
    }
    Ok(inserted)
}

async fn insert_settlements(
    tx: &mut Tx<'_>,
    import_id: i64,
    rows: &[SettlementRow],
) -> Result<usize, sqlx::Error> {
    let mut inserted = 0;
    for chunk in rows.chunks(INSERT_BATCH_ROWS) {
        let result = sqlx::query(
            "INSERT INTO settlement_lines (txn_id, txn_type, payment_id, order_ref, settlement_id,
                 settlement_utr, settled_on, txn_at, method, gross_paise, fee_paise, gst_paise,
                 net_paise, import_id)
             SELECT u.*, $14
             FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::text[], $6::text[],
                         $7::date[], $8::timestamptz[], $9::text[], $10::int8[], $11::int8[],
                         $12::int8[], $13::int8[]) AS u
             ON CONFLICT (txn_id) DO NOTHING",
        )
        .bind(chunk.iter().map(|r| r.txn_id.as_str()).collect::<Vec<_>>())
        .bind(
            chunk
                .iter()
                .map(|r| r.txn_type.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|r| r.payment_id.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|r| r.order_ref.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|r| r.settlement_id.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|r| r.settlement_utr.as_deref())
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|r| r.settled_on).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.txn_at).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.method.as_str()).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.gross_paise).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.fee_paise).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.gst_paise).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.net_paise).collect::<Vec<_>>())
        .bind(import_id)
        .execute(&mut **tx)
        .await?;
        inserted += result.rows_affected() as usize;
    }
    Ok(inserted)
}

async fn insert_bank(
    tx: &mut Tx<'_>,
    import_id: i64,
    account_ref: &str,
    rows: &[BankRow],
) -> Result<usize, sqlx::Error> {
    let mut inserted = 0;
    for chunk in rows.chunks(INSERT_BATCH_ROWS) {
        let result = sqlx::query(
            "INSERT INTO bank_transactions (row_fingerprint, txn_date, value_date, narration,
                 ref_no, debit_paise, credit_paise, balance_paise, account_ref, import_id)
             SELECT u.*, $9, $10
             FROM UNNEST($1::bytea[], $2::date[], $3::date[], $4::text[], $5::text[],
                         $6::int8[], $7::int8[], $8::int8[]) AS u
             ON CONFLICT (account_ref, row_fingerprint) DO NOTHING",
        )
        .bind(
            chunk
                .iter()
                .map(|r| r.fingerprint.to_vec())
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|r| r.txn_date).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.value_date).collect::<Vec<_>>())
        .bind(
            chunk
                .iter()
                .map(|r| r.narration.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|r| r.ref_no.as_deref())
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|r| r.debit_paise).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.credit_paise).collect::<Vec<_>>())
        .bind(chunk.iter().map(|r| r.balance_paise).collect::<Vec<_>>())
        .bind(account_ref)
        .bind(import_id)
        .execute(&mut **tx)
        .await?;
        inserted += result.rows_affected() as usize;
    }
    Ok(inserted)
}

async fn insert_errors(
    tx: &mut Tx<'_>,
    import_id: i64,
    errors: &[RowError],
) -> Result<(), sqlx::Error> {
    for chunk in errors.chunks(INSERT_BATCH_ROWS) {
        sqlx::query(
            "INSERT INTO import_errors (line_no, raw_line, reason, import_id)
             SELECT u.*, $4 FROM UNNEST($1::int4[], $2::text[], $3::text[]) AS u",
        )
        .bind(
            chunk
                .iter()
                .map(|e| i32::try_from(e.line_no).unwrap_or(i32::MAX))
                .collect::<Vec<_>>(),
        )
        .bind(
            chunk
                .iter()
                .map(|e| e.raw_line.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(chunk.iter().map(|e| e.reason.as_str()).collect::<Vec<_>>())
        .bind(import_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}
