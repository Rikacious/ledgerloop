//! LedgerLoop reconciliation engine.
//!
//! The router lives in the library (not in `main.rs`) so integration tests can
//! build the exact same app and call it in-process, without binding a port.

pub mod config;
pub mod ingest;
pub mod money;
mod routes;

use axum::{Router, routing::get};
use sqlx::PgPool;

/// Shared state handed to every request handler. `PgPool` is an `Arc` inside,
/// so cloning it per request is cheap.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/health", get(routes::health::health))
        .with_state(state)
}
