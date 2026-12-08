//! The worker loop and the job handlers.
//!
//! One iteration ([`run_once`]): fail jobs whose last lease expired, claim one job, renew
//! its lease in the background while the handler runs, then record success or a failed
//! attempt (with backoff). When the queue is empty the loop sleeps for `poll`.
//!
//! Shutdown: when the shutdown signal arrives the loop stops claiming, but a job that is
//! already running is finished first (`docker compose stop` waits 10 s by default before
//! killing; a run longer than that is killed and recovered by the lease, see §7.6).

use std::hash::{BuildHasher, RandomState};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::watch;

use super::queue::{self, Backoff, FailOutcome, Job, KIND_RECONCILE};
use crate::recon::store;

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// How long a claim lasts without a heartbeat.
    pub lease: Duration,
    /// How often a running job renews its lease. Must be well under `lease`.
    pub heartbeat: Duration,
    /// Sleep between polls of an empty queue.
    pub poll: Duration,
    pub backoff: Backoff,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            lease: Duration::from_secs(60),
            heartbeat: Duration::from_secs(20),
            poll: Duration::from_secs(1),
            backoff: Backoff::default(),
        }
    }
}

/// `<host>-<pid>`: unique per process, and readable in `jobs.locked_by`. Docker sets
/// HOSTNAME to the container id.
pub fn worker_id() -> String {
    let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "local".to_owned());
    format!("{host}-{}", std::process::id())
}

/// Runs until `shutdown` turns true. Database errors are logged and retried after `poll`,
/// so a database restart doesn't kill the worker.
pub async fn run(pool: PgPool, config: WorkerConfig, mut shutdown: watch::Receiver<bool>) {
    let id = worker_id();
    tracing::info!(worker = %id, "worker started");
    while !*shutdown.borrow() {
        let idle = match run_once(&pool, &config, &id).await {
            Ok(claimed) => !claimed,
            Err(e) => {
                tracing::error!(worker = %id, error = %e, "worker iteration failed");
                true
            }
        };
        if idle {
            tokio::select! {
                () = tokio::time::sleep(config.poll) => {}
                _ = shutdown.changed() => {}
            }
        }
    }
    tracing::info!(worker = %id, "worker stopped");
}

/// One iteration. Returns whether a job was claimed (and processed).
pub async fn run_once(
    pool: &PgPool,
    config: &WorkerConfig,
    worker: &str,
) -> Result<bool, sqlx::Error> {
    let reaped = queue::reap_expired(pool).await?;
    if reaped > 0 {
        tracing::warn!(reaped, "failed jobs whose last attempt's lease expired");
    }
    let Some(job) = queue::claim(pool, worker, config.lease).await? else {
        return Ok(false);
    };
    tracing::info!(job_id = job.id, kind = %job.kind, attempt = job.attempts, worker, "job claimed");

    let heartbeat = tokio::spawn(keep_lease(pool.clone(), job.clone(), config.clone()));
    let started = Instant::now();
    let outcome = handle(pool, &job).await;
    heartbeat.abort();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    match outcome {
        Ok(mut result) => {
            // Peak resident memory of this process so far (VmHWM), not of this job alone.
            if let Some(kb) = peak_rss_kb() {
                result["peak_rss_kb"] = json!(kb);
            }
            result["elapsed_ms"] = json!(elapsed_ms);
            if queue::complete(pool, &job, &result).await? {
                tracing::info!(job_id = job.id, %result, "job succeeded");
            } else {
                tracing::warn!(
                    job_id = job.id,
                    "lease lost before completion; result not recorded"
                );
            }
        }
        Err(error) => {
            let retry_in = config.backoff.delay(job.attempts, random_unit());
            let fate = queue::fail(pool, &job, &error, retry_in).await?;
            match fate {
                FailOutcome::Retrying => tracing::warn!(
                    job_id = job.id, attempt = job.attempts, %error,
                    retry_in_ms = retry_in.as_millis() as u64, "job attempt failed; will retry"
                ),
                FailOutcome::Failed => tracing::error!(
                    job_id = job.id, attempt = job.attempts, %error, "job failed for good"
                ),
                FailOutcome::LeaseLost => tracing::warn!(
                    job_id = job.id, %error, "job attempt failed after its lease was lost"
                ),
            }
        }
    }
    Ok(true)
}

/// Renews the lease every `heartbeat` until aborted, or until the job is no longer ours.
async fn keep_lease(pool: PgPool, job: Job, config: WorkerConfig) {
    let mut tick = tokio::time::interval(config.heartbeat);
    tick.tick().await; // the first tick is immediate; the claim just set the lease
    loop {
        tick.tick().await;
        match queue::heartbeat(&pool, &job, config.lease).await {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(job_id = job.id, "lease lost: another worker has this job");
                return;
            }
            // A missed heartbeat is not fatal: the lease is three heartbeats long.
            Err(e) => tracing::warn!(job_id = job.id, error = %e, "heartbeat failed"),
        }
    }
}

/// Dispatches on `kind`. An `Err` is recorded as a failed attempt.
async fn handle(pool: &PgPool, job: &Job) -> Result<Value, String> {
    match job.kind.as_str() {
        KIND_RECONCILE => reconcile(pool, job).await,
        other => Err(format!("unknown job kind {other:?}")),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconcilePayload {
    pub as_of: Option<NaiveDate>,
}

async fn reconcile(pool: &PgPool, job: &Job) -> Result<Value, String> {
    let payload: ReconcilePayload =
        serde_json::from_value(job.payload.clone()).map_err(|e| format!("bad payload: {e}"))?;
    // Crash recovery: a run an earlier attempt left `running` will never finish.
    let abandoned = store::abandon_runs(pool, job.id)
        .await
        .map_err(|e| e.to_string())?;
    if abandoned > 0 {
        tracing::warn!(
            job_id = job.id,
            abandoned,
            "marked runs of an earlier attempt as failed"
        );
    }
    let summary = store::run(pool, payload.as_of, Some(job.id))
        .await
        .map_err(|e| e.to_string())?;
    Ok(json!({ "run_id": summary.id }))
}

/// Peak resident set size ("high water mark") of this process in kB, from
/// `/proc/self/status`. Linux only (the containers); `None` elsewhere.
pub fn peak_rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
}

/// A random number in [0, 1) for backoff jitter. `RandomState` is seeded randomly per
/// instance, which is plenty for spreading retries and avoids a dependency on `rand`.
fn random_unit() -> f64 {
    let bits = RandomState::new().hash_one(Instant::now());
    (bits >> 11) as f64 / (1u64 << 53) as f64
}
