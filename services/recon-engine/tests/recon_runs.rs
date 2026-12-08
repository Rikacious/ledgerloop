//! End-to-end tests for reconciliation runs: import the datagen fixtures through the real
//! router into a fresh database (`#[sqlx::test]`), run `POST /recon-runs`, and read the
//! results back through the API.

use std::collections::{BTreeMap, BTreeSet};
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

fn fixture_in(set: &str, name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(set)
        .join(name);
    std::fs::read(path).unwrap()
}

/// Anomaly counts per type in the fixture's `ground_truth.csv`.
fn truth_counts() -> BTreeMap<String, i64> {
    truth_counts_in("small")
}

fn truth_counts_in(set: &str) -> BTreeMap<String, i64> {
    let bytes = fixture_in(set, "ground_truth.csv");
    let mut reader = csv::Reader::from_reader(bytes.as_slice());
    let mut counts = BTreeMap::new();
    for r in reader.records() {
        *counts.entry(r.unwrap()[1].to_owned()).or_default() += 1;
    }
    counts
}

async fn send(router: Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, json)
}

async fn upload(pool: &PgPool, set: &str, kind: &str, file: &str, account: Option<&str>) {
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
    let (status, json) = send(app(AppState::new(pool.clone())), request).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
}

async fn import_fixtures(pool: &PgPool) {
    import_set(pool, "small").await;
}

async fn import_set(pool: &PgPool, set: &str) {
    upload(pool, set, "orders", "orders.csv", None).await;
    upload(pool, set, "settlements", "settlements.csv", None).await;
    upload(pool, set, "bank", "bank.csv", Some("ACC-0001")).await;
}

async fn post_run(pool: &PgPool, body: &'static str) -> (StatusCode, Value) {
    let request = Request::post("/recon-runs")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    send(app(AppState::new(pool.clone())), request).await
}

async fn get(pool: &PgPool, uri: &str) -> (StatusCode, Value) {
    let request = Request::get(uri).body(Body::empty()).unwrap();
    send(app(AppState::new(pool.clone())), request).await
}

/// Every exception of a run, following `next_after_id` with the given page size.
async fn all_exceptions(pool: &PgPool, run_id: i64, page: i64) -> Vec<Value> {
    let mut out = Vec::new();
    let mut after = 0;
    loop {
        let (status, json) = get(
            pool,
            &format!("/recon-runs/{run_id}/exceptions?limit={page}&after_id={after}"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{json}");
        out.extend(json["exceptions"].as_array().unwrap().iter().cloned());
        match json["next_after_id"].as_i64() {
            Some(next) => after = next,
            None => return out,
        }
    }
}

#[sqlx::test]
async fn run_on_the_fixtures_finds_the_injected_anomalies(pool: PgPool) {
    import_fixtures(&pool).await;
    let (status, run) = post_run(&pool, "").await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    assert_eq!(run["status"], "succeeded");
    assert!(run["finished_at"].is_string());
    assert!(run["error"].is_null());

    let by_kind: BTreeMap<String, i64> = run["exceptions_by_kind"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v["count"].as_i64().unwrap()))
        .collect();
    assert_eq!(by_kind, truth_counts());
    assert_eq!(
        run["exceptions_total"].as_i64().unwrap(),
        truth_counts().values().sum::<i64>()
    );

    // Matches were stored: one per matched order and batch.
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM order_settlement_matches")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, run["orders_matched"].as_i64().unwrap());
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM batch_bank_matches")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, run["batches_matched"].as_i64().unwrap());

    let (status, again) = get(&pool, &format!("/recon-runs/{}", run["id"])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["exceptions_by_kind"], run["exceptions_by_kind"]);
}

#[sqlx::test]
async fn sweeps_are_stored_as_many_to_one_matches(pool: PgPool) {
    import_set(&pool, "sweeps").await;
    let (status, run) = post_run(&pool, "").await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    assert_eq!(run["status"], "succeeded");
    let by_kind: BTreeMap<String, i64> = run["exceptions_by_kind"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v["count"].as_i64().unwrap()))
        .collect();
    assert_eq!(by_kind, truth_counts_in("sweeps"));
    assert_eq!(run["subset_cap_exceeded"], 0);
    assert_eq!(run["subset_ambiguous"], 0);

    // The answer key's sweeps: (number of bank rows, number of batches they pay).
    let bytes = fixture_in("sweeps", "payouts.csv");
    let mut reader = csv::Reader::from_reader(bytes.as_slice());
    let sizes: Vec<i64> = reader
        .records()
        .map(|r| r.unwrap()[3].split(';').count() as i64)
        .filter(|&n| n > 1)
        .collect();
    let (rows, batches): (i64, i64) = sqlx::query_as(
        "SELECT count(DISTINCT bank_transaction_id), count(*) FROM batch_bank_matches
         WHERE method IN ('day_total', 'subset_sum')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((rows, batches), (sizes.len() as i64, sizes.iter().sum()));
}

#[sqlx::test]
async fn a_second_run_gives_the_same_exception_keys(pool: PgPool) {
    import_fixtures(&pool).await;
    let (_, first) = post_run(&pool, "{}").await;
    let (_, second) = post_run(&pool, "{}").await;
    assert_ne!(first["id"], second["id"]);
    let keys = |list: Vec<Value>| -> BTreeSet<String> {
        list.iter()
            .map(|e| e["exception_key"].as_str().unwrap().to_owned())
            .collect()
    };
    let a = keys(all_exceptions(&pool, first["id"].as_i64().unwrap(), 1000).await);
    let b = keys(all_exceptions(&pool, second["id"].as_i64().unwrap(), 1000).await);
    assert!(!a.is_empty());
    assert_eq!(a, b);
}

#[sqlx::test]
async fn pages_return_every_exception_exactly_once(pool: PgPool) {
    import_fixtures(&pool).await;
    let (_, run) = post_run(&pool, "").await;
    let id = run["id"].as_i64().unwrap();
    let whole = all_exceptions(&pool, id, 10_000).await;
    let paged = all_exceptions(&pool, id, 5).await;
    assert_eq!(whole, paged);
    let ids: BTreeSet<i64> = paged.iter().map(|e| e["id"].as_i64().unwrap()).collect();
    assert_eq!(ids.len(), paged.len());

    // Kind filter.
    let (status, json) = get(
        &pool,
        &format!("/recon-runs/{id}/exceptions?kind=excess_fee"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list = json["exceptions"].as_array().unwrap();
    assert_eq!(list.len() as i64, truth_counts()["excess_fee"]);
    assert!(list.iter().all(|e| e["kind"] == "excess_fee"));
}

#[sqlx::test]
async fn as_of_controls_what_counts_as_missing(pool: PgPool) {
    import_fixtures(&pool).await;
    // Before any order is due, nothing can be missing yet.
    let (status, run) = post_run(&pool, r#"{"as_of": "2026-11-02"}"#).await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    assert_eq!(run["as_of"], "2026-11-02");
    assert!(run["exceptions_by_kind"]["missing_settlement"].is_null());
}

#[sqlx::test]
async fn bad_requests_are_rejected(pool: PgPool) {
    let (status, _) = get(&pool, "/recon-runs/999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get(&pool, "/recon-runs/999/exceptions").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, json) = post_run(&pool, r#"{"as_of": "yesterday"}"#).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");

    let (_, run) = post_run(&pool, "").await; // empty database: a valid, empty run
    assert_eq!(run["status"], "succeeded");
    assert_eq!(run["exceptions_total"], 0);
    let (status, _) = get(
        &pool,
        &format!("/recon-runs/{}/exceptions?kind=nonsense", run["id"]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
