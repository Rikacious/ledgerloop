//! `POST /payables` and `GET /payables`: the receiving end of invoice-extractor's outbox.
//! The outbox delivers at least once, so a repeat must be harmless and a changed bill loud.

mod common;

use axum::http::StatusCode;
use common::{get, post_json};
use serde_json::{Value, json};
use sqlx::PgPool;

fn payable(invoice_no: &str) -> Value {
    json!({
        "supplier_gstin": "27AAPFU0939F1ZV",
        "supplier_name": "Shree Ganesh Packaging Pvt Ltd",
        "invoice_no": invoice_no,
        "invoice_date": "2026-10-17",
        "financial_year": "2026-27",
        "total_paise": 12_372_100,
        "taxable_paise": 10_484_830,
        "source_invoice_id": 7
    })
}

async fn post(pool: &PgPool, body: &Value) -> (StatusCode, Value) {
    post_json(pool, "/payables", &body.to_string()).await
}

async fn count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM payables")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test]
async fn a_new_payable_is_created(pool: PgPool) {
    let (status, body) = post(&pool, &payable("INV/26-27/0042")).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["invoice_no"], "INV/26-27/0042");
    assert_eq!(body["total_paise"], 12_372_100);
    assert!(body["id"].as_i64().unwrap() > 0);
    assert_eq!(count(&pool).await, 1);
}

#[sqlx::test]
async fn the_same_payable_again_is_200_and_stores_nothing(pool: PgPool) {
    let (_, first) = post(&pool, &payable("INV-1")).await;
    let (status, again) = post(&pool, &payable("INV-1")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["id"], first["id"]);
    assert_eq!(again["received_at"], first["received_at"]);
    assert_eq!(count(&pool).await, 1);
}

#[sqlx::test]
async fn the_same_bill_with_a_different_amount_is_a_conflict(pool: PgPool) {
    post(&pool, &payable("INV-1")).await;
    let mut changed = payable("INV-1");
    changed["total_paise"] = json!(12_372_000);
    changed["source_invoice_id"] = json!(8);
    let (status, body) = post(&pool, &changed).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["differing_fields"],
        json!(["total_paise", "source_invoice_id"])
    );
    assert_eq!(body["existing"]["total_paise"], 12_372_100);
    assert_eq!(count(&pool).await, 1); // never silently overwritten
}

#[sqlx::test]
async fn the_bill_key_is_per_supplier_and_financial_year(pool: PgPool) {
    post(&pool, &payable("INV-1")).await;
    let mut other_supplier = payable("INV-1");
    other_supplier["supplier_gstin"] = json!("29AAGCB7383J1Z4");
    assert_eq!(post(&pool, &other_supplier).await.0, StatusCode::CREATED);
    let mut next_year = payable("INV-1");
    next_year["invoice_date"] = json!("2027-04-01");
    next_year["financial_year"] = json!("2027-28");
    assert_eq!(post(&pool, &next_year).await.0, StatusCode::CREATED);
    assert_eq!(count(&pool).await, 3);
}

#[sqlx::test]
async fn invalid_payables_are_422_with_every_problem(pool: PgPool) {
    let mut bad = payable("inv 42");
    bad["supplier_gstin"] = json!("27AAPFU0939F1ZW"); // wrong check character
    bad["financial_year"] = json!("2025-26");
    bad["total_paise"] = json!(-1);
    let (status, body) = post(&pool, &bad).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let error = body["error"].as_str().unwrap();
    for field in [
        "supplier_gstin",
        "invoice_no",
        "financial_year",
        "total_paise",
    ] {
        assert!(error.contains(field), "{field} missing from {error}");
    }
    assert_eq!(count(&pool).await, 0);
}

#[sqlx::test]
async fn malformed_bodies_are_422_json(pool: PgPool) {
    for body in [
        "not json".to_owned(),
        json!({"supplier_gstin": "27AAPFU0939F1ZV"}).to_string(), // missing fields
        {
            let mut v = payable("INV-1");
            v["total_paise"] = json!(123.5); // never a float
            v.to_string()
        },
        {
            let mut v = payable("INV-1");
            v["gst_paise"] = json!(1); // unknown field
            v.to_string()
        },
    ] {
        let (status, response) = post_json(&pool, "/payables", &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(response["error"].is_string(), "{response}");
    }
}

#[sqlx::test]
async fn list_pages_by_id_and_filters_by_supplier(pool: PgPool) {
    for n in 1..=5 {
        post(&pool, &payable(&format!("INV-{n}"))).await;
    }
    let mut other = payable("INV-9");
    other["supplier_gstin"] = json!("29AAGCB7383J1Z4");
    post(&pool, &other).await;

    let (status, page) = get(&pool, "/payables?limit=4").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["payables"].as_array().unwrap().len(), 4);
    let after = page["next_after_id"].as_i64().unwrap();
    let (_, rest) = get(&pool, &format!("/payables?limit=4&after_id={after}")).await;
    assert_eq!(rest["payables"].as_array().unwrap().len(), 2);
    assert!(rest["next_after_id"].is_null());

    let (_, theirs) = get(&pool, "/payables?supplier_gstin=29AAGCB7383J1Z4").await;
    let theirs = theirs["payables"].as_array().unwrap();
    assert_eq!(theirs.len(), 1);
    assert_eq!(theirs[0]["invoice_no"], "INV-9");
}

/// Two deliveries of the same bill racing: exactly one insert wins, the other sees it.
#[sqlx::test]
async fn concurrent_deliveries_store_one_payable(pool: PgPool) {
    let body = payable("INV-RACE");
    let calls = (0..8).map(|_| {
        let pool = pool.clone();
        let body = body.clone();
        tokio::spawn(async move { post(&pool, &body).await.0 })
    });
    let mut statuses = Vec::new();
    for call in calls {
        statuses.push(call.await.unwrap());
    }
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CREATED)
            .count(),
        1
    );
    assert!(statuses.iter().all(|s| s.is_success()), "{statuses:?}");
    assert_eq!(count(&pool).await, 1);
}

/// Outbox rows queued before the extractor sent `taxable_paise` must still deliver.
#[sqlx::test]
async fn taxable_paise_is_optional_but_checked(pool: PgPool) {
    let mut legacy = payable("INV-OLD");
    legacy.as_object_mut().unwrap().remove("taxable_paise");
    let (status, body) = post(&pool, &legacy).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body["taxable_paise"].is_null());
    // The same bill now with a taxable value is different content: a conflict.
    let (status, body) = post(&pool, &payable("INV-OLD")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["differing_fields"], json!(["taxable_paise"]));

    let mut over = payable("INV-2");
    over["taxable_paise"] = json!(12_372_101);
    let (status, body) = post(&pool, &over).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["error"].as_str().unwrap().contains("taxable_paise"));
}
