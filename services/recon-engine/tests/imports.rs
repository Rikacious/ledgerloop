//! End-to-end tests for `POST /imports` and `GET /imports/{id}`: multipart upload through
//! the real router into a fresh database per test (`#[sqlx::test]`), using the datagen
//! fixtures in `tests/fixtures/small`.

use std::collections::BTreeSet;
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

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/small")
        .join(name);
    std::fs::read(path).unwrap()
}

fn malformed_lines(file: &str) -> Vec<u64> {
    let bytes = fixture("malformed.csv");
    let mut reader = csv::Reader::from_reader(bytes.as_slice());
    let lines: BTreeSet<u64> = reader
        .records()
        .map(|r| r.unwrap())
        .filter(|r| &r[0] == file)
        .map(|r| r[1].parse().unwrap())
        .collect();
    lines.into_iter().collect()
}

fn data_rows(bytes: &[u8]) -> u64 {
    bytes.iter().filter(|&&b| b == b'\n').count() as u64 - 1
}

/// The first `n` data rows of a fixture, with its header.
fn head(name: &str, n: usize) -> Vec<u8> {
    let text = String::from_utf8(fixture(name)).unwrap();
    let mut out: String = text.lines().take(n + 1).collect::<Vec<_>>().join("\n");
    out.push('\n');
    out.into_bytes()
}

struct Upload<'a> {
    kind: Option<&'a str>,
    account_ref: Option<&'a str>,
    file: Option<(&'a str, Vec<u8>)>,
}

impl<'a> Upload<'a> {
    fn new(kind: &'a str, file_name: &'a str, bytes: Vec<u8>) -> Self {
        Self {
            kind: Some(kind),
            account_ref: None,
            file: Some((file_name, bytes)),
        }
    }

    fn account(mut self, account_ref: &'a str) -> Self {
        self.account_ref = Some(account_ref);
        self
    }

    fn body(&self) -> Vec<u8> {
        let mut body = Vec::new();
        let mut text_part = |name: &str, value: &str| {
            body.extend_from_slice(
                format!(
                    "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
                )
                .as_bytes(),
            );
        };
        if let Some(kind) = self.kind {
            text_part("kind", kind);
        }
        if let Some(account) = self.account_ref {
            text_part("account_ref", account);
        }
        if let Some((file_name, bytes)) = &self.file {
            body.extend_from_slice(
                format!(
                    "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; \
                     filename=\"{file_name}\"\r\nContent-Type: text/csv\r\n\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(bytes);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        body
    }
}

async fn send(router: Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, json)
}

async fn post(pool: &PgPool, upload: &Upload<'_>) -> (StatusCode, Value) {
    post_with(app(AppState::new(pool.clone())), upload).await
}

async fn post_with(router: Router, upload: &Upload<'_>) -> (StatusCode, Value) {
    let request = Request::post("/imports")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(upload.body()))
        .unwrap();
    send(router, request).await
}

async fn get(pool: &PgPool, uri: &str) -> (StatusCode, Value) {
    let request = Request::get(uri).body(Body::empty()).unwrap();
    send(app(AppState::new(pool.clone())), request).await
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    let sql = match table {
        "orders" => "SELECT count(*) FROM orders",
        "settlement_lines" => "SELECT count(*) FROM settlement_lines",
        "bank_transactions" => "SELECT count(*) FROM bank_transactions",
        "imports" => "SELECT count(*) FROM imports",
        "import_errors" => "SELECT count(*) FROM import_errors",
        other => panic!("unknown table {other}"),
    };
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

fn error_lines(body: &Value) -> Vec<u64> {
    body["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["line_no"].as_u64().unwrap())
        .collect()
}

#[sqlx::test]
async fn imports_each_fixture_file_and_reports_malformed_rows(pool: PgPool) {
    for (kind, file, table, account) in [
        ("orders", "orders.csv", "orders", None),
        ("settlements", "settlements.csv", "settlement_lines", None),
        ("bank", "bank.csv", "bank_transactions", Some("ACC-0001")),
    ] {
        let bytes = fixture(file);
        let total = data_rows(&bytes);
        let malformed = malformed_lines(file);
        let mut upload = Upload::new(kind, file, bytes);
        if let Some(a) = account {
            upload = upload.account(a);
        }

        let (status, body) = post(&pool, &upload).await;

        assert_eq!(status, StatusCode::CREATED, "{kind}: {body}");
        assert_eq!(body["duplicate_file"], false);
        assert_eq!(body["rows_total"], total);
        assert_eq!(body["rows_rejected"], malformed.len() as u64);
        assert_eq!(body["rows_inserted"], total - malformed.len() as u64);
        assert_eq!(body["rows_duplicate"], 0);
        assert_eq!(error_lines(&body), malformed, "{kind}: reported lines");
        assert_eq!(body["errors_truncated"], false);
        assert!(body["elapsed_ms"].is_i64());
        assert_eq!(
            count(&pool, table).await as u64,
            total - malformed.len() as u64
        );
    }
    assert_eq!(count(&pool, "imports").await, 3);
}

#[sqlx::test]
async fn reimporting_the_same_file_creates_nothing(pool: PgPool) {
    let upload = Upload::new("orders", "orders.csv", fixture("orders.csv"));
    let (first_status, first) = post(&pool, &upload).await;
    assert_eq!(first_status, StatusCode::CREATED);
    let orders_before = count(&pool, "orders").await;
    let errors_before = count(&pool, "import_errors").await;

    let (status, again) = post(&pool, &upload).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["duplicate_file"], true);
    assert_eq!(again["id"], first["id"], "returns the original import");
    assert_eq!(again["rows_inserted"], 0);
    assert_eq!(count(&pool, "orders").await, orders_before);
    assert_eq!(count(&pool, "import_errors").await, errors_before);
    assert_eq!(count(&pool, "imports").await, 1);
}

#[sqlx::test]
async fn overlapping_orders_are_deduplicated_by_order_id(pool: PgPool) {
    post(
        &pool,
        &Upload::new("orders", "orders.csv", fixture("orders.csv")),
    )
    .await;
    let before = count(&pool, "orders").await;

    // A later export: the first 300 rows again, plus one new order.
    let mut overlap = head("orders.csv", 300);
    overlap.extend_from_slice(
        b"ORD-9999999,2026-12-01T10:00:00+05:30,CUST-000001,250.00,upi,pay_new000001,paid,0.00\n",
    );
    let (status, body) = post(&pool, &Upload::new("orders", "later.csv", overlap)).await;

    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["duplicate_file"], false);
    assert_eq!(body["rows_inserted"], 1, "only the new order is stored");
    let malformed_in_overlap = malformed_lines("orders.csv")
        .iter()
        .filter(|&&l| l <= 301)
        .count() as u64;
    assert_eq!(body["rows_rejected"], malformed_in_overlap);
    assert_eq!(body["rows_duplicate"], 300 - malformed_in_overlap);
    assert_eq!(count(&pool, "orders").await, before + 1);
}

#[sqlx::test]
async fn overlapping_bank_statements_are_deduplicated_by_fingerprint(pool: PgPool) {
    let full = Upload::new("bank", "bank.csv", fixture("bank.csv")).account("ACC-0001");
    post(&pool, &full).await;
    let before = count(&pool, "bank_transactions").await;

    // The first 15 rows again, as a different (overlapping) statement file.
    let overlap = head("bank.csv", 15);
    let malformed = malformed_lines("bank.csv")
        .iter()
        .filter(|&&l| l <= 16)
        .count() as u64;
    let (status, body) = post(
        &pool,
        &Upload::new("bank", "bank-part.csv", overlap.clone()).account("ACC-0001"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["rows_inserted"], 0);
    assert_eq!(body["rows_duplicate"], 15 - malformed);
    assert_eq!(count(&pool, "bank_transactions").await, before);

    // The same rows under another account are different transactions. The file hash is
    // unique per kind, so a byte-identical file can't be reused: add a trailing newline.
    let mut other_account_file = overlap;
    other_account_file.push(b'\n');
    let (status, body) = post(
        &pool,
        &Upload::new("bank", "bank-acc2.csv", other_account_file).account("ACC-0002"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["rows_inserted"], 15 - malformed);
}

#[sqlx::test]
async fn get_import_returns_counts_and_paged_errors(pool: PgPool) {
    let (_, created) = post(
        &pool,
        &Upload::new("orders", "orders.csv", fixture("orders.csv")),
    )
    .await;
    let id = created["id"].as_i64().unwrap();
    let malformed = malformed_lines("orders.csv");

    let (status, body) = get(&pool, &format!("/imports/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows_total"], created["rows_total"]);
    assert_eq!(error_lines(&body), malformed);
    assert!(body["errors"][0]["reason"].as_str().unwrap().len() > 5);
    assert!(!body["errors"][0]["raw_line"].as_str().unwrap().is_empty());

    let (_, limited) = get(&pool, &format!("/imports/{id}?limit=5")).await;
    assert_eq!(error_lines(&limited), &malformed[..5]);
    assert_eq!(limited["errors_truncated"], true);

    let (status, _) = get(&pool, "/imports/999999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn rejects_invalid_requests_without_storing_anything(pool: PgPool) {
    let orders = fixture("orders.csv");
    let cases: Vec<(Upload, StatusCode, &str)> = vec![
        (
            Upload::new("bank", "bank.csv", fixture("bank.csv")),
            StatusCode::UNPROCESSABLE_ENTITY,
            "account_ref is required",
        ),
        (
            Upload::new("orders", "orders.csv", orders.clone()).account("ACC-1"),
            StatusCode::UNPROCESSABLE_ENTITY,
            "only allowed for bank",
        ),
        (
            Upload::new("invoices", "orders.csv", orders.clone()),
            StatusCode::UNPROCESSABLE_ENTITY,
            "unknown kind",
        ),
        (
            // A settlement report uploaded as orders: wrong header.
            Upload::new("orders", "settlements.csv", fixture("settlements.csv")),
            StatusCode::UNPROCESSABLE_ENTITY,
            "unexpected header",
        ),
        (
            Upload::new("orders", "empty.csv", Vec::new()),
            StatusCode::UNPROCESSABLE_ENTITY,
            "file is empty",
        ),
        (
            Upload {
                kind: Some("orders"),
                account_ref: None,
                file: None,
            },
            StatusCode::BAD_REQUEST,
            "missing multipart field `file`",
        ),
        (
            Upload {
                kind: None,
                account_ref: None,
                file: Some(("orders.csv", orders)),
            },
            StatusCode::BAD_REQUEST,
            "missing multipart field `kind`",
        ),
    ];
    for (upload, expected_status, message) in cases {
        let (status, body) = post(&pool, &upload).await;
        assert_eq!(status, expected_status, "{body}");
        let error = body["error"].as_str().unwrap_or_default();
        assert!(error.contains(message), "expected {message:?} in {error:?}");
    }
    assert_eq!(count(&pool, "imports").await, 0);
    assert_eq!(count(&pool, "orders").await, 0);
}

#[sqlx::test]
async fn upload_over_the_size_limit_is_rejected_with_413(pool: PgPool) {
    let router = app(AppState {
        max_upload_bytes: 1024,
        ..AppState::new(pool.clone())
    });
    let upload = Upload::new("orders", "orders.csv", fixture("orders.csv")); // ~57 KB
    let (status, _) = post_with(router, &upload).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(count(&pool, "imports").await, 0);
}

/// Decision 25: rows are deduplicated with NOT EXISTS, which is race-free only because
/// imports of one kind take turns (advisory lock). Two overlapping files uploaded at the
/// same time must both succeed and store every order exactly once.
#[sqlx::test]
async fn concurrent_overlapping_imports_both_succeed(pool: PgPool) {
    let full = Upload::new("orders", "orders.csv", fixture("orders.csv"));
    let part = Upload::new("orders", "first-300.csv", head("orders.csv", 300));
    let ((status_a, a), (status_b, b)) = tokio::join!(post(&pool, &full), post(&pool, &part));
    assert_eq!(status_a, StatusCode::CREATED, "{a}");
    assert_eq!(status_b, StatusCode::CREATED, "{b}");

    let stored = count(&pool, "orders").await;
    let inserted = a["rows_inserted"].as_i64().unwrap() + b["rows_inserted"].as_i64().unwrap();
    assert_eq!(
        inserted, stored,
        "every order stored once, by one of the two imports"
    );
    let valid = data_rows(&fixture("orders.csv")) - malformed_lines("orders.csv").len() as u64;
    assert_eq!(stored as u64, valid);
}

#[sqlx::test]
async fn lists_recent_imports_newest_first_a_page_at_a_time(pool: PgPool) {
    let (status, empty) = get(&pool, "/imports").await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["items"], serde_json::json!([]));
    assert!(empty["next_before_id"].is_null());

    let mut ids = Vec::new();
    for upload in [
        Upload::new("orders", "orders.csv", fixture("orders.csv")),
        Upload::new("settlements", "settlements.csv", fixture("settlements.csv")),
        Upload::new("bank", "bank.csv", fixture("bank.csv")).account("ACC-0001"),
    ] {
        let (status, json) = post(&pool, &upload).await;
        assert_eq!(status, StatusCode::CREATED, "{json}");
        ids.push(json["id"].as_i64().unwrap());
    }

    let (status, page) = get(&pool, "/imports?limit=2").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["items"].as_array().unwrap();
    let got: Vec<i64> = items.iter().map(|i| i["id"].as_i64().unwrap()).collect();
    assert_eq!(got, vec![ids[2], ids[1]]);
    assert_eq!(items[0]["kind"], "bank");
    assert_eq!(items[0]["account_ref"], "ACC-0001");
    assert!(
        items[0].get("errors").is_none(),
        "the list leaves out row errors"
    );
    assert_eq!(page["next_before_id"], ids[1]);

    let (_, rest) = get(&pool, &format!("/imports?limit=2&before_id={}", ids[1])).await;
    let got: Vec<i64> = rest["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_i64().unwrap())
        .collect();
    assert_eq!(got, vec![ids[0]]);
    assert!(rest["next_before_id"].is_null());
}
