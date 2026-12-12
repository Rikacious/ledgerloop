//! Helpers shared by the integration tests that go through the HTTP router: committed
//! fixtures, multipart uploads, and JSON requests.
#![allow(dead_code)] // each test crate uses a different subset

use std::collections::BTreeMap;
use std::path::PathBuf;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use recon_engine::{AppState, app};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

const BOUNDARY: &str = "ledgerloop-test-boundary";

/// A file from `tests/fixtures/<set>/`.
pub fn fixture_in(set: &str, name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(set)
        .join(name);
    std::fs::read(path).unwrap()
}

/// Anomaly counts per type in a fixture set's `ground_truth.csv`.
pub fn truth_counts_in(set: &str) -> BTreeMap<String, i64> {
    let bytes = fixture_in(set, "ground_truth.csv");
    let mut reader = csv::Reader::from_reader(bytes.as_slice());
    let mut counts = BTreeMap::new();
    for r in reader.records() {
        *counts.entry(r.unwrap()[1].to_owned()).or_default() += 1;
    }
    counts
}

pub async fn send(router: Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, json)
}

pub async fn call(pool: &PgPool, request: Request<Body>) -> (StatusCode, Value) {
    send(app(AppState::new(pool.clone())), request).await
}

pub async fn get(pool: &PgPool, uri: &str) -> (StatusCode, Value) {
    call(pool, Request::get(uri).body(Body::empty()).unwrap()).await
}

pub async fn post_json(pool: &PgPool, uri: &str, body: &str) -> (StatusCode, Value) {
    let request = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap();
    call(pool, request).await
}

pub async fn patch_json(pool: &PgPool, uri: &str, body: &str) -> (StatusCode, Value) {
    patch_json_as(pool, uri, body, None).await
}

/// A PATCH as the dashboard's proxy sends it: with `X-Reviewer` set to the signed-in user.
pub async fn patch_json_as(
    pool: &PgPool,
    uri: &str,
    body: &str,
    reviewer: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Request::patch(uri).header(header::CONTENT_TYPE, "application/json");
    if let Some(r) = reviewer {
        request = request.header("x-reviewer", r);
    }
    call(pool, request.body(Body::from(body.to_owned())).unwrap()).await
}

pub async fn upload(pool: &PgPool, set: &str, kind: &str, file: &str, account: Option<&str>) {
    let mut body = Vec::new();
    let mut part = |name: &str, value: &str| {
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    };
    part("kind", kind);
    if let Some(a) = account {
        part("account_ref", a);
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file}\"\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&fixture_in(set, file));
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let request = Request::post("/imports")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(body))
        .unwrap();
    let (status, json) = call(pool, request).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
}

/// Imports a fixture set's three files through `POST /imports`.
pub async fn import_set(pool: &PgPool, set: &str) {
    upload(pool, set, "orders", "orders.csv", None).await;
    upload(pool, set, "settlements", "settlements.csv", None).await;
    upload(pool, set, "bank", "bank.csv", Some("ACC-0001")).await;
}
