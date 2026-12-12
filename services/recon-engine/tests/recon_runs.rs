//! End-to-end tests for reconciliation runs: import the datagen fixtures through the real
//! router into a fresh database (`#[sqlx::test]`), run `POST /recon-runs`, and read the
//! results back through the API.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use axum::http::StatusCode;
use common::{fixture_in, get, import_set, post_json, truth_counts_in};
use serde_json::Value;
use sqlx::PgPool;

/// Anomaly counts per type in the `small` fixture's `ground_truth.csv`.
fn truth_counts() -> BTreeMap<String, i64> {
    truth_counts_in("small")
}

async fn import_fixtures(pool: &PgPool) {
    import_set(pool, "small").await;
}

async fn post_run(pool: &PgPool, body: &'static str) -> (StatusCode, Value) {
    post_json(pool, "/recon-runs", body).await
}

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

#[sqlx::test]
async fn lists_recent_runs_newest_first(pool: PgPool) {
    let (status, empty) = get(&pool, "/recon-runs").await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["items"], serde_json::json!([]));

    import_fixtures(&pool).await;
    let (_, first) = post_run(&pool, r#"{"as_of": "2026-11-02"}"#).await;
    let (_, second) = post_run(&pool, "").await;

    let (status, page) = get(&pool, "/recon-runs?limit=1").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let newest = &page["items"][0];
    assert_eq!(newest["id"], second["id"]);
    assert_eq!(newest["status"], "succeeded");
    assert_eq!(newest["orders_matched"], second["orders_matched"]);
    assert_eq!(newest["exceptions_total"], second["exceptions_total"]);
    assert_eq!(page["next_before_id"], second["id"]);

    let (_, rest) = get(&pool, &format!("/recon-runs?before_id={}", second["id"])).await;
    let items = rest["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], first["id"]);
    assert_eq!(items[0]["as_of"], "2026-11-02");
    assert!(rest["next_before_id"].is_null());
}
