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
//! thread -> one transaction: claim the hash, COPY the rows into a temp staging table and
//! `INSERT ... SELECT ... ON CONFLICT DO NOTHING` from it (decision 21), insert row errors,
//! record counts -> commit. Parsing happens before the transaction opens, so the transaction
//! only holds locks while writing.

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

/// Rows per UNNEST INSERT statement (row errors here, run results in `recon::store`). Each
/// batch binds one array per column, so there are only ~10 parameters per statement
/// whatever the batch size.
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

/// One `imports` row: its counts without the row errors. Also the item of `GET /imports`.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct ImportRecord {
    pub id: i64,
    pub kind: String,
    pub file_name: String,
    pub account_ref: Option<String>,
    pub rows_total: i32,
    pub rows_inserted: i32,
    pub rows_duplicate: i32,
    pub rows_rejected: i32,
    pub elapsed_ms: Option<i64>,
    pub created_at: DateTime<Utc>,
}

/// One page of `GET /imports`, newest first.
#[derive(Debug, Serialize)]
pub struct ImportPage {
    pub items: Vec<ImportRecord>,
    /// Pass as `before_id` to get the next (older) page; `null` on the last page.
    pub next_before_id: Option<i64>,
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
    let parse_ms = millis(started);

    let writing = Instant::now();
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

    // One import per kind at a time (decision 25): the inserts below skip existing keys with
    // NOT EXISTS instead of ON CONFLICT, which is only race-free if no other transaction is
    // inserting the same kind meanwhile. Released at commit or rollback.
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(IMPORT_LOCK_NAMESPACE)
        .bind(new.kind.lock_key())
        .execute(&mut *tx)
        .await?;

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
    let elapsed_ms = millis(started);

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
    let write_ms = millis(writing);

    // parse_ms includes hashing and the duplicate-file lookup; write_ms is the transaction.
    tracing::info!(
        import_id,
        kind = %new.kind,
        total,
        inserted,
        duplicate,
        rejected,
        parse_ms,
        write_ms,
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

/// `GET /imports`: newest first, keyset on `id < before_id` so a page stays stable while
/// new files arrive at the top. Fetches one extra row to know whether there is a next page.
pub async fn list_imports(
    pool: &PgPool,
    before_id: Option<i64>,
    limit: i64,
) -> Result<ImportPage, sqlx::Error> {
    let mut items: Vec<ImportRecord> = sqlx::query_as(concat!(
        "SELECT ",
        record_columns!(),
        " FROM imports WHERE ($1::int8 IS NULL OR id < $1) ORDER BY id DESC LIMIT $2"
    ))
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
    Ok(ImportPage {
        items,
        next_before_id,
    })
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

fn millis(since: Instant) -> i64 {
    i64::try_from(since.elapsed().as_millis()).unwrap_or(i64::MAX)
}

fn count(n: usize) -> Result<i32, ImportError> {
    i32::try_from(n).map_err(|_| ImportError::Invalid("file has too many rows".into()))
}

type Tx<'a> = Transaction<'a, Postgres>;

/// Bytes per CopyData message sent to Postgres.
const COPY_CHUNK_BYTES: usize = 1 << 20;

/// Loads `data` (COPY text format) into a fresh temp table: `create` makes it, `copy` is the
/// `COPY ... FROM STDIN` statement. The table is dropped when the transaction commits.
async fn copy_to_staging(
    tx: &mut Tx<'_>,
    create: &'static str,
    copy: &'static str,
    data: &[u8],
) -> Result<(), sqlx::Error> {
    sqlx::query(create).execute(&mut **tx).await?;
    let mut copy_in = tx.copy_in_raw(copy).await?;
    for chunk in data.chunks(COPY_CHUNK_BYTES) {
        copy_in.send(chunk).await?;
    }
    copy_in.finish().await?;
    Ok(())
}

/// First key of `pg_advisory_xact_lock(int, int)` for imports; the second is the kind.
const IMPORT_LOCK_NAMESPACE: i32 = 0x1e_d6e7;

// Each kind: COPY the parsed rows into a staging table (decision 21), then one
// INSERT ... SELECT that deduplicates without ON CONFLICT (decision 25):
// - DISTINCT ON (key) ... ORDER BY key, ord keeps the first occurrence of a key repeated
//   inside the file, as before;
// - NOT EXISTS skips keys already in the table (an overlapping file);
// - the outer ORDER BY ord inserts in file order.
// ON CONFLICT did the same, but as a speculative insertion per row: 56-59 s against 32 s
// for 1M orders (J-011). NOT EXISTS is safe only under the per-kind advisory lock taken in
// `import_file`.

async fn insert_orders(
    tx: &mut Tx<'_>,
    import_id: i64,
    rows: &[OrderRow],
) -> Result<usize, sqlx::Error> {
    let mut w = CopyText::with_capacity(rows.len() * 160);
    for r in rows {
        w.text(&r.order_id);
        w.timestamp(r.created_at);
        w.date(r.business_date);
        w.text(&r.customer_ref);
        w.int(r.amount_paise);
        w.text(&r.payment_method);
        w.text(&r.payment_id);
        w.text(&r.status);
        w.int(r.refunded_paise);
        w.end_row();
    }
    copy_to_staging(
        tx,
        "CREATE TEMP TABLE stage_orders (
             ord bigint GENERATED ALWAYS AS IDENTITY, order_id text, created_at timestamptz,
             business_date date, customer_ref text, amount_paise int8, payment_method text,
             payment_id text, status text, refunded_paise int8) ON COMMIT DROP",
        "COPY stage_orders (order_id, created_at, business_date, customer_ref, amount_paise,
             payment_method, payment_id, status, refunded_paise) FROM STDIN",
        w.as_bytes(),
    )
    .await?;
    let result = sqlx::query(
        "INSERT INTO orders (order_id, created_at, business_date, customer_ref, amount_paise,
             payment_method, payment_id, status, refunded_paise, import_id)
         SELECT order_id, created_at, business_date, customer_ref, amount_paise,
                payment_method, payment_id, status, refunded_paise, $1
         FROM (SELECT DISTINCT ON (order_id) * FROM stage_orders ORDER BY order_id, ord) s
         WHERE NOT EXISTS (SELECT 1 FROM orders o WHERE o.order_id = s.order_id)
         ORDER BY ord",
    )
    .bind(import_id)
    .execute(&mut **tx)
    .await?;
    Ok(result.rows_affected() as usize)
}

async fn insert_settlements(
    tx: &mut Tx<'_>,
    import_id: i64,
    rows: &[SettlementRow],
) -> Result<usize, sqlx::Error> {
    let mut w = CopyText::with_capacity(rows.len() * 200);
    for r in rows {
        w.text(&r.txn_id);
        w.text(r.txn_type.as_str());
        w.text(&r.payment_id);
        w.text(&r.order_ref);
        w.text(&r.settlement_id);
        w.opt_text(r.settlement_utr.as_deref());
        w.date(r.settled_on);
        w.timestamp(r.txn_at);
        w.text(&r.method);
        w.int(r.gross_paise);
        w.int(r.fee_paise);
        w.int(r.gst_paise);
        w.int(r.net_paise);
        w.end_row();
    }
    copy_to_staging(
        tx,
        "CREATE TEMP TABLE stage_settlements (
             ord bigint GENERATED ALWAYS AS IDENTITY, txn_id text, txn_type text,
             payment_id text, order_ref text, settlement_id text, settlement_utr text,
             settled_on date, txn_at timestamptz, method text, gross_paise int8,
             fee_paise int8, gst_paise int8, net_paise int8) ON COMMIT DROP",
        "COPY stage_settlements (txn_id, txn_type, payment_id, order_ref, settlement_id,
             settlement_utr, settled_on, txn_at, method, gross_paise, fee_paise, gst_paise,
             net_paise) FROM STDIN",
        w.as_bytes(),
    )
    .await?;
    let result = sqlx::query(
        "INSERT INTO settlement_lines (txn_id, txn_type, payment_id, order_ref, settlement_id,
             settlement_utr, settled_on, txn_at, method, gross_paise, fee_paise, gst_paise,
             net_paise, import_id)
         SELECT txn_id, txn_type, payment_id, order_ref, settlement_id, settlement_utr,
                settled_on, txn_at, method, gross_paise, fee_paise, gst_paise, net_paise, $1
         FROM (SELECT DISTINCT ON (txn_id) * FROM stage_settlements ORDER BY txn_id, ord) s
         WHERE NOT EXISTS (SELECT 1 FROM settlement_lines l WHERE l.txn_id = s.txn_id)
         ORDER BY ord",
    )
    .bind(import_id)
    .execute(&mut **tx)
    .await?;
    Ok(result.rows_affected() as usize)
}

async fn insert_bank(
    tx: &mut Tx<'_>,
    import_id: i64,
    account_ref: &str,
    rows: &[BankRow],
) -> Result<usize, sqlx::Error> {
    let mut w = CopyText::with_capacity(rows.len() * 200);
    for r in rows {
        w.bytea(&r.fingerprint);
        w.date(r.txn_date);
        w.date(r.value_date);
        w.text(&r.narration);
        w.opt_text(r.ref_no.as_deref());
        w.int(r.debit_paise);
        w.int(r.credit_paise);
        w.int(r.balance_paise);
        w.end_row();
    }
    copy_to_staging(
        tx,
        "CREATE TEMP TABLE stage_bank (
             ord bigint GENERATED ALWAYS AS IDENTITY, row_fingerprint bytea, txn_date date,
             value_date date, narration text, ref_no text, debit_paise int8,
             credit_paise int8, balance_paise int8) ON COMMIT DROP",
        "COPY stage_bank (row_fingerprint, txn_date, value_date, narration, ref_no,
             debit_paise, credit_paise, balance_paise) FROM STDIN",
        w.as_bytes(),
    )
    .await?;
    let result = sqlx::query(
        "INSERT INTO bank_transactions (row_fingerprint, txn_date, value_date, narration,
             ref_no, debit_paise, credit_paise, balance_paise, account_ref, import_id)
         SELECT row_fingerprint, txn_date, value_date, narration, ref_no, debit_paise,
                credit_paise, balance_paise, $1, $2
         FROM (SELECT DISTINCT ON (row_fingerprint) * FROM stage_bank
               ORDER BY row_fingerprint, ord) s
         WHERE NOT EXISTS (SELECT 1 FROM bank_transactions b
                           WHERE b.account_ref = $1 AND b.row_fingerprint = s.row_fingerprint)
         ORDER BY ord",
    )
    .bind(account_ref)
    .bind(import_id)
    .execute(&mut **tx)
    .await?;
    Ok(result.rows_affected() as usize)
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

/// Rows in PostgreSQL's COPY **text** format: tab-separated columns, one row per line, `\N`
/// for NULL, and backslash escapes for `\`, tab, newline and carriage return.
///
/// Text rather than CSV format because it keeps NULL and the empty string apart without
/// per-column options: `\N` is NULL, an empty field is `''`.
struct CopyText {
    buf: Vec<u8>,
    row_started: bool,
}

impl CopyText {
    fn with_capacity(bytes: usize) -> Self {
        Self {
            buf: Vec::with_capacity(bytes),
            row_started: false,
        }
    }

    fn sep(&mut self) {
        if self.row_started {
            self.buf.push(b'\t');
        }
        self.row_started = true;
    }

    fn text(&mut self, value: &str) {
        self.sep();
        for b in value.bytes() {
            match b {
                b'\\' => self.buf.extend_from_slice(b"\\\\"),
                b'\t' => self.buf.extend_from_slice(b"\\t"),
                b'\n' => self.buf.extend_from_slice(b"\\n"),
                b'\r' => self.buf.extend_from_slice(b"\\r"),
                _ => self.buf.push(b),
            }
        }
    }

    fn opt_text(&mut self, value: Option<&str>) {
        match value {
            Some(v) => self.text(v),
            None => {
                self.sep();
                self.buf.extend_from_slice(b"\\N");
            }
        }
    }

    fn int(&mut self, value: i64) {
        self.sep();
        self.buf.extend_from_slice(value.to_string().as_bytes());
    }

    fn date(&mut self, value: NaiveDate) {
        self.sep();
        self.buf.extend_from_slice(value.to_string().as_bytes());
    }

    /// RFC 3339 with an explicit offset, so the session time zone can't change its meaning.
    fn timestamp(&mut self, value: DateTime<Utc>) {
        self.sep();
        self.buf.extend_from_slice(value.to_rfc3339().as_bytes());
    }

    /// bytea in hex form, `\x...`, with the backslash escaped for the text format.
    fn bytea(&mut self, value: &[u8]) {
        self.sep();
        self.buf.extend_from_slice(b"\\\\x");
        for b in value {
            self.buf.extend_from_slice(format!("{b:02x}").as_bytes());
        }
    }

    fn end_row(&mut self) {
        self.buf.push(b'\n');
        self.row_started = false;
    }

    fn as_bytes(&self) -> &[u8] {
        &self.buf
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn copy_text_escapes_and_marks_nulls() {
        let mut w = CopyText::with_capacity(0);
        w.text("a\tb\\c\nd\re");
        w.opt_text(None);
        w.opt_text(Some(""));
        w.int(-4_200);
        w.date(NaiveDate::from_ymd_opt(2026, 11, 1).unwrap());
        w.timestamp(Utc.with_ymd_and_hms(2026, 11, 1, 4, 30, 0).unwrap());
        w.bytea(&[0x00, 0xab]);
        w.end_row();
        w.text("next");
        w.end_row();
        assert_eq!(
            String::from_utf8(w.as_bytes().to_vec()).unwrap(),
            "a\\tb\\\\c\\nd\\re\t\\N\t\t-4200\t2026-11-01\t2026-11-01T04:30:00+00:00\t\\\\x00ab\nnext\n"
        );
    }
}
