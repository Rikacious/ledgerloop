//! The job queue: one `jobs` table in Postgres.
//!
//! **Claiming.** One statement picks the oldest due job and marks it running:
//! `SELECT … FOR UPDATE SKIP LOCKED LIMIT 1` inside an `UPDATE`. Two workers claiming at the
//! same moment lock different rows (SKIP LOCKED steps over a row another transaction has
//! locked instead of waiting for it), so a job is never handed to two workers at once.
//!
//! **Leases.** A claimed job carries `lease_expires_at`. The worker renews it with
//! heartbeats; if the worker dies, the lease runs out and another worker reclaims the job.
//!
//! **Fencing.** Every claim increments `attempts`. Heartbeat, complete and fail all require
//! `attempts` to still equal the value the worker claimed, so a worker that lost its lease
//! (paused, partitioned) can't overwrite the outcome of the attempt that replaced it.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::PgPool;

pub const KIND_RECONCILE: &str = "reconcile";

/// A job as a worker holds it after claiming.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub payload: Value,
    /// This attempt's number (1 for the first). Also the fencing token.
    pub attempts: i32,
    pub max_attempts: i32,
}

/// A job as `GET /jobs/{id}` shows it.
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct JobView {
    pub id: i64,
    pub kind: String,
    pub payload: Value,
    pub status: String,
    pub attempts: i32,
    pub max_attempts: i32,
    pub run_after: DateTime<Utc>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub locked_by: Option<String>,
    pub last_error: Option<String>,
    pub result: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What `fail` did with the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailOutcome {
    /// Back in the queue, due after the backoff.
    Retrying,
    /// That was the last attempt.
    Failed,
    /// This worker no longer holds the job (its lease expired and it was reclaimed).
    LeaseLost,
}

pub async fn enqueue(
    pool: &PgPool,
    kind: &str,
    payload: &Value,
    max_attempts: i32,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO jobs (kind, payload, max_attempts) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(kind)
    .bind(payload)
    .bind(max_attempts)
    .fetch_one(pool)
    .await
}

/// Claims the oldest due job, if any: a queued job whose `run_after` has passed, or a
/// running job whose lease expired (its worker is presumed dead) and that has attempts
/// left. `clock_timestamp()` rather than `now()` so the times are real even inside a longer
/// transaction (J-007).
pub async fn claim(
    pool: &PgPool,
    worker_id: &str,
    lease: Duration,
) -> Result<Option<Job>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE jobs
         SET status = 'running', attempts = attempts + 1, locked_by = $1,
             lease_expires_at = clock_timestamp() + make_interval(secs => $2),
             updated_at = clock_timestamp()
         WHERE id = (
             SELECT id FROM jobs
             WHERE (status = 'queued' AND run_after <= clock_timestamp())
                OR (status = 'running' AND lease_expires_at < clock_timestamp()
                    AND attempts < max_attempts)
             ORDER BY run_after, id
             FOR UPDATE SKIP LOCKED
             LIMIT 1)
         RETURNING id, kind, payload, attempts, max_attempts",
    )
    .bind(worker_id)
    .bind(lease.as_secs_f64())
    .fetch_optional(pool)
    .await
}

/// Extends the lease. `false` means the job is no longer this worker's.
pub async fn heartbeat(pool: &PgPool, job: &Job, lease: Duration) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE jobs
         SET lease_expires_at = clock_timestamp() + make_interval(secs => $3),
             updated_at = clock_timestamp()
         WHERE id = $1 AND attempts = $2 AND status = 'running'",
    )
    .bind(job.id)
    .bind(job.attempts)
    .bind(lease.as_secs_f64())
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Records success. `false` means the lease was lost and the result was not recorded.
pub async fn complete(pool: &PgPool, job: &Job, result: &Value) -> Result<bool, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE jobs
         SET status = 'succeeded', result = $3, lease_expires_at = NULL, last_error = NULL,
             updated_at = clock_timestamp()
         WHERE id = $1 AND attempts = $2 AND status = 'running'",
    )
    .bind(job.id)
    .bind(job.attempts)
    .bind(result)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Records a failed attempt: back to `queued` after `retry_in`, or `failed` if it was the
/// last attempt.
pub async fn fail(
    pool: &PgPool,
    job: &Job,
    error: &str,
    retry_in: Duration,
) -> Result<FailOutcome, sqlx::Error> {
    let status: Option<String> = sqlx::query_scalar(
        "UPDATE jobs
         SET status = CASE WHEN attempts >= max_attempts THEN 'failed' ELSE 'queued' END,
             run_after = CASE WHEN attempts >= max_attempts THEN run_after
                              ELSE clock_timestamp() + make_interval(secs => $4) END,
             last_error = $3, lease_expires_at = NULL, updated_at = clock_timestamp()
         WHERE id = $1 AND attempts = $2 AND status = 'running'
         RETURNING status",
    )
    .bind(job.id)
    .bind(job.attempts)
    .bind(error)
    .bind(retry_in.as_secs_f64())
    .fetch_optional(pool)
    .await?;
    Ok(match status.as_deref() {
        Some("failed") => FailOutcome::Failed,
        Some(_) => FailOutcome::Retrying,
        None => FailOutcome::LeaseLost,
    })
}

/// Fails jobs whose *last* attempt's lease expired: no worker will claim them again
/// (`claim` skips them), so without this they would stay `running` forever.
pub async fn reap_expired(pool: &PgPool) -> Result<u64, sqlx::Error> {
    let done = sqlx::query(
        "UPDATE jobs
         SET status = 'failed', lease_expires_at = NULL, updated_at = clock_timestamp(),
             last_error = coalesce(last_error || '; ', '')
                          || 'lease expired on the last attempt (worker lost)'
         WHERE status = 'running' AND lease_expires_at < clock_timestamp()
           AND attempts >= max_attempts",
    )
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}

pub async fn get(pool: &PgPool, id: i64) -> Result<Option<JobView>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, kind, payload, status, attempts, max_attempts, run_after, lease_expires_at,
                locked_by, last_error, result, created_at, updated_at
         FROM jobs WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Retry delay: `base × 2^(attempt − 1)`, capped, then spread by ±`jitter` so that many
/// jobs failing together (say, the database restarting) don't all retry in the same second.
#[derive(Debug, Clone)]
pub struct Backoff {
    pub base: Duration,
    pub cap: Duration,
    /// Fraction, e.g. 0.2 for ±20%. 0 makes the schedule exact (tests).
    pub jitter: f64,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            base: Duration::from_secs(5),
            cap: Duration::from_secs(300),
            jitter: 0.2,
        }
    }
}

impl Backoff {
    /// Delay after failed attempt number `attempt` (1-based). `unit` is a random number in
    /// [0, 1): 0.5 gives the exact schedule, 0 the low end, values near 1 the high end.
    pub fn delay(&self, attempt: i32, unit: f64) -> Duration {
        let doublings = attempt.saturating_sub(1).clamp(0, 30) as u32;
        let exact = self
            .base
            .saturating_mul(1u32 << doublings.min(31))
            .min(self.cap);
        exact.mul_f64(1.0 + self.jitter * (2.0 * unit.clamp(0.0, 1.0) - 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_from_5_s_and_stops_at_5_min() {
        let b = Backoff {
            jitter: 0.0,
            ..Backoff::default()
        };
        let secs: Vec<u64> = (1..=9).map(|a| b.delay(a, 0.5).as_secs()).collect();
        assert_eq!(secs, vec![5, 10, 20, 40, 80, 160, 300, 300, 300]);
        assert_eq!(b.delay(1_000, 0.5).as_secs(), 300); // no overflow
    }

    #[test]
    fn jitter_stays_within_20_percent() {
        let b = Backoff::default();
        assert_eq!(b.delay(2, 0.0), Duration::from_secs(8)); // 10 s − 20%
        assert_eq!(b.delay(2, 0.5), Duration::from_secs(10));
        assert_eq!(b.delay(2, 1.0), Duration::from_secs(12)); // 10 s + 20%
    }
}
