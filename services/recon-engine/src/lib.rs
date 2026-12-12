//! LedgerLoop reconciliation engine.
//!
//! The router lives in the library (not in `main.rs`) so integration tests can
//! build the exact same app and call it in-process, without binding a port.

pub mod config;
pub mod error;
pub mod importer;
pub mod ingest;
pub mod jobs;
pub mod money;
pub mod payables;
pub mod recon;
mod routes;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, patch, post};
use sqlx::PgPool;

/// Shared state handed to every request handler. `PgPool` is an `Arc` inside,
/// so cloning it per request is cheap.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    /// Upload limit for `POST /imports`, in bytes.
    pub max_upload_bytes: usize,
    /// Attempts a job queued by the API gets (`JOB_MAX_ATTEMPTS`).
    pub job_max_attempts: i32,
}

impl AppState {
    /// State with the default upload limit and job attempts.
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            max_upload_bytes: config::DEFAULT_MAX_UPLOAD_MB * 1024 * 1024,
            job_max_attempts: config::DEFAULT_JOB_MAX_ATTEMPTS,
        }
    }
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/health", get(routes::health::health))
        .route(
            "/imports",
            // Only uploads get the large limit; every other route keeps axum's 2 MB default.
            post(routes::imports::create)
                .layer(DefaultBodyLimit::max(state.max_upload_bytes))
                .get(routes::imports::list),
        )
        .route("/imports/{id}", get(routes::imports::get))
        .route(
            "/recon-runs",
            post(routes::recon_runs::create).get(routes::recon_runs::list),
        )
        .route("/recon-runs/{id}", get(routes::recon_runs::get))
        .route(
            "/recon-runs/{id}/exceptions",
            get(routes::recon_runs::exceptions),
        )
        .route(
            "/reconciliations",
            post(routes::jobs::create_reconciliation),
        )
        .route("/jobs/{id}", get(routes::jobs::get))
        .route("/exceptions", get(routes::exceptions::list))
        .route("/exceptions/{id}", patch(routes::exceptions::update))
        .route("/exceptions/{id}/events", get(routes::exceptions::events))
        .route("/matches", get(routes::reports::matches))
        .route("/reports/daily", get(routes::reports::daily))
        .route("/summary", get(routes::reports::summary))
        .route(
            "/payables",
            post(routes::payables::create).get(routes::payables::list),
        )
        .with_state(state)
}
