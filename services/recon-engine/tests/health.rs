//! `/health` integration tests. The router is called in-process with
//! `tower::ServiceExt::oneshot`, so no TCP port is bound.
//!
//! `#[sqlx::test]` needs `DATABASE_URL` pointing at a running Postgres. It
//! creates a fresh throwaway database per test and applies `./migrations` to it.

use std::time::Duration;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use recon_engine::{AppState, app};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;

async fn get_health(pool: PgPool) -> (StatusCode, Value) {
    let response = app(AppState::new(pool))
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[sqlx::test]
async fn health_is_200_when_database_is_reachable(pool: PgPool) {
    let (status, body) = get_health(pool).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "status": "ok", "db": "ok" }));
}

#[tokio::test]
async fn health_is_503_when_database_is_unreachable() {
    // Port 1 on localhost has nothing listening, so connecting fails fast.
    // connect_lazy doesn't connect until the first query.
    let pool = PgPoolOptions::new()
        .acquire_timeout(Duration::from_millis(500))
        .connect_lazy("postgres://nobody:nobody@127.0.0.1:1/nothing")
        .unwrap();

    let (status, body) = get_health(pool).await;

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body, json!({ "status": "degraded", "db": "unreachable" }));
}
