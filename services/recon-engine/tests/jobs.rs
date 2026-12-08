//! The job queue and worker against a real Postgres (`#[sqlx::test]`): concurrent claims,
//! leases, retries with backoff, reaping, crash recovery, and the HTTP endpoints.

use std::collections::BTreeSet;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use recon_engine::jobs::queue::{self, FailOutcome, KIND_RECONCILE};
use recon_engine::jobs::worker::{self, WorkerConfig};
use recon_engine::{AppState, app};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

const LONG: Duration = Duration::from_secs(600);

async fn enqueue(pool: &PgPool, max_attempts: i32) -> i64 {
    queue::enqueue(pool, KIND_RECONCILE, &json!({}), max_attempts)
        .await
        .unwrap()
}

async fn status_of(pool: &PgPool, id: i64) -> (String, i32, Option<String>) {
    sqlx::query_as("SELECT status, attempts, last_error FROM jobs WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn call(pool: &PgPool, request: Request<Body>) -> (StatusCode, Value) {
    let response = app(AppState::new(pool.clone()))
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn post(pool: &PgPool, uri: &str, body: &'static str) -> (StatusCode, Value) {
    let request = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    call(pool, request).await
}

async fn get(pool: &PgPool, uri: &str) -> (StatusCode, Value) {
    call(pool, Request::get(uri).body(Body::empty()).unwrap()).await
}

#[sqlx::test]
async fn concurrent_claims_never_hand_out_a_job_twice(pool: PgPool) {
    let mut queued = BTreeSet::new();
    for _ in 0..40 {
        queued.insert(enqueue(&pool, 3).await);
    }
    // Four workers race for the same rows until the queue is empty.
    let mut tasks = Vec::new();
    for w in 0..4 {
        let pool = pool.clone();
        tasks.push(tokio::spawn(async move {
            let mut mine = Vec::new();
            while let Some(job) = queue::claim(&pool, &format!("w{w}"), LONG).await.unwrap() {
                mine.push(job.id);
            }
            mine
        }));
    }
    let mut claimed = Vec::new();
    for t in tasks {
        claimed.extend(t.await.unwrap());
    }
    let unique: BTreeSet<i64> = claimed.iter().copied().collect();
    assert_eq!(claimed.len(), unique.len(), "a job was claimed twice");
    assert_eq!(unique, queued);
}

#[sqlx::test]
async fn an_expired_lease_is_reclaimed_and_fences_out_the_old_worker(pool: PgPool) {
    let id = enqueue(&pool, 3).await;
    // A zero lease expires at once: as if the worker died right after claiming.
    let first = queue::claim(&pool, "dead", Duration::ZERO)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((first.id, first.attempts), (id, 1));

    let second = queue::claim(&pool, "alive", LONG).await.unwrap().unwrap();
    assert_eq!((second.id, second.attempts), (id, 2));

    // The first worker comes back: it may no longer touch the job.
    assert!(!queue::heartbeat(&pool, &first, LONG).await.unwrap());
    assert!(!queue::complete(&pool, &first, &json!({})).await.unwrap());
    let fate = queue::fail(&pool, &first, "late", Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(fate, FailOutcome::LeaseLost);

    assert!(queue::heartbeat(&pool, &second, LONG).await.unwrap());
    assert!(
        queue::complete(&pool, &second, &json!({"ok": true}))
            .await
            .unwrap()
    );
    assert_eq!(status_of(&pool, id).await, ("succeeded".into(), 2, None));
}

#[sqlx::test]
async fn a_failed_attempt_waits_for_its_backoff_then_the_last_one_fails(pool: PgPool) {
    let id = enqueue(&pool, 2).await;
    let job = queue::claim(&pool, "w", LONG).await.unwrap().unwrap();
    let fate = queue::fail(&pool, &job, "boom 1", Duration::from_secs(3_600))
        .await
        .unwrap();
    assert_eq!(fate, FailOutcome::Retrying);
    let (status, attempts, error) = status_of(&pool, id).await;
    assert_eq!(
        (status.as_str(), attempts, error.as_deref()),
        ("queued", 1, Some("boom 1"))
    );
    // Not due for an hour.
    assert!(queue::claim(&pool, "w", LONG).await.unwrap().is_none());

    sqlx::query("UPDATE jobs SET run_after = now() WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let job = queue::claim(&pool, "w", LONG).await.unwrap().unwrap();
    assert_eq!(job.attempts, 2);
    let fate = queue::fail(&pool, &job, "boom 2", Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(fate, FailOutcome::Failed);
    assert_eq!(
        status_of(&pool, id).await,
        ("failed".into(), 2, Some("boom 2".into()))
    );
    assert!(queue::claim(&pool, "w", LONG).await.unwrap().is_none());
}

#[sqlx::test]
async fn a_lost_last_attempt_is_reaped_as_failed(pool: PgPool) {
    let id = enqueue(&pool, 1).await;
    queue::claim(&pool, "dead", Duration::ZERO)
        .await
        .unwrap()
        .unwrap();
    // No attempts left, so nobody may reclaim it ...
    assert!(queue::claim(&pool, "w", LONG).await.unwrap().is_none());
    // ... and the reaper fails it instead of leaving it `running` forever.
    assert_eq!(queue::reap_expired(&pool).await.unwrap(), 1);
    let (status, attempts, error) = status_of(&pool, id).await;
    assert_eq!((status.as_str(), attempts), ("failed", 1));
    assert!(error.unwrap().contains("lease expired"));
}

#[sqlx::test]
async fn a_worker_iteration_runs_a_queued_reconciliation(pool: PgPool) {
    let (status, body) = post(&pool, "/reconciliations", r#"{"as_of": "2026-12-01"}"#).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job_id = body["job_id"].as_i64().unwrap();

    let config = WorkerConfig::default();
    assert!(worker::run_once(&pool, &config, "w").await.unwrap());
    assert!(
        !worker::run_once(&pool, &config, "w").await.unwrap(),
        "queue is empty"
    );

    let (status, job) = get(&pool, &format!("/jobs/{job_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(job["status"], "succeeded");
    assert_eq!(job["attempts"], 1);
    assert!(job["lease_expires_at"].is_null());
    let run_id = job["result"]["run_id"].as_i64().unwrap();

    let (_, run) = get(&pool, &format!("/recon-runs/{run_id}")).await;
    assert_eq!(run["status"], "succeeded");
    assert_eq!(run["job_id"], job_id);
    assert_eq!(run["as_of"], "2026-12-01");
}

#[sqlx::test]
async fn a_reclaimed_job_marks_the_crashed_attempts_run_as_failed(pool: PgPool) {
    let id = enqueue(&pool, 3).await;
    // Attempt 1 claims the job, starts a run, and dies.
    queue::claim(&pool, "dead", Duration::ZERO)
        .await
        .unwrap()
        .unwrap();
    let crashed: i64 = sqlx::query_scalar(
        "INSERT INTO recon_runs (as_of, job_id) VALUES ('2026-12-01', $1) RETURNING id",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();

    // Attempt 2 (another worker) reclaims it after the lease ran out.
    assert!(
        worker::run_once(&pool, &WorkerConfig::default(), "alive")
            .await
            .unwrap()
    );

    let (status, error): (String, Option<String>) =
        sqlx::query_as("SELECT status, error FROM recon_runs WHERE id = $1")
            .bind(crashed)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "failed");
    assert!(error.unwrap().starts_with("abandoned"));
    let (job_status, attempts, _) = status_of(&pool, id).await;
    assert_eq!((job_status.as_str(), attempts), ("succeeded", 2));
    let runs: i64 = sqlx::query_scalar("SELECT count(*) FROM recon_runs WHERE job_id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(runs, 2);
}

#[sqlx::test]
async fn bad_requests_are_rejected(pool: PgPool) {
    for body in [
        r#"{"as_of": "yesterday"}"#,
        r#"{"asof": "2026-12-01"}"#,
        "[1",
    ] {
        let (status, json) = post(&pool, "/reconciliations", body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {json}");
    }
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(queued, 0);
    let (status, _) = post(&pool, "/reconciliations", "").await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, _) = get(&pool, "/jobs/999999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
