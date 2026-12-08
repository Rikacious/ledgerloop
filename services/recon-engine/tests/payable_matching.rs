//! Stage 5 end to end, through the API: import a supplier-payments statement, receive the
//! payables, run a reconciliation, and compare every match and exception with the answer
//! key of `datagen-payments` (fixture `payments`: 120 payables, 4 of each anomaly, seed 5).

mod common;

use std::collections::{BTreeMap, BTreeSet};

use axum::http::StatusCode;
use common::{fixture_in, get, post_json, upload};
use serde_json::Value;
use sqlx::PgPool;

const SET: &str = "payments";

struct Truth {
    /// Bill key ("gstin/fy/invoice_no") -> (method, bank refs) for payables that should match.
    matches: BTreeMap<String, (String, BTreeSet<String>)>,
    /// (kind, identity, delta): payable kinds by bill key, debit kinds by bank ref.
    exceptions: BTreeSet<(String, String, i64)>,
    payables: usize,
}

fn truth() -> Truth {
    let bytes = fixture_in(SET, "payments_truth.csv");
    let mut reader = csv::Reader::from_reader(bytes.as_slice());
    let mut t = Truth {
        matches: BTreeMap::new(),
        exceptions: BTreeSet::new(),
        payables: 0,
    };
    for row in reader.deserialize::<BTreeMap<String, String>>() {
        let r = row.unwrap();
        let bill = format!(
            "{}/{}/{}",
            r["supplier_gstin"], r["financial_year"], r["invoice_no"]
        );
        let delta: i64 = r["delta_paise"].parse().unwrap();
        if r["record"] == "payable" {
            t.payables += 1;
            if !r["method"].is_empty() {
                let refs = r["bank_refs"].split(';').map(str::to_owned).collect();
                t.matches.insert(bill.clone(), (r["method"].clone(), refs));
            }
            if !r["exception"].is_empty() {
                t.exceptions.insert((r["exception"].clone(), bill, delta));
            }
        } else {
            let identity = r["bank_refs"].clone();
            t.exceptions
                .insert((r["exception"].clone(), identity, delta));
        }
    }
    t
}

async fn load(pool: &PgPool) {
    upload(pool, SET, "bank", "bank_payments.csv", Some("ACC-PAY-01")).await;
    let bodies = String::from_utf8(fixture_in(SET, "payables.jsonl")).unwrap();
    for line in bodies.lines() {
        let (status, body) = post_json(pool, "/payables", line).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
}

#[sqlx::test]
async fn stage_5_reproduces_the_answer_key(pool: PgPool) {
    let t = truth();
    load(&pool).await;
    let (status, run) = post_json(&pool, "/recon-runs", "{}").await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    let run_id = run["id"].as_i64().unwrap();
    assert_eq!(run["as_of"], "2026-12-29");

    // Every payable that should match does, by the expected method and debit; no others.
    let (_, page) = get(
        &pool,
        &format!("/matches?type=payable&run_id={run_id}&limit=10000"),
    )
    .await;
    let mut found: BTreeMap<String, (String, BTreeSet<String>)> = BTreeMap::new();
    for m in page["matches"].as_array().unwrap() {
        let s = |k: &str| m[k].as_str().unwrap().to_owned();
        let bill = format!("{}/2026-27/{}", s("supplier_gstin"), s("invoice_no"));
        let entry = found
            .entry(bill)
            .or_insert_with(|| (s("method"), BTreeSet::new()));
        entry.1.insert(s("bank_ref"));
    }
    assert_eq!(found, t.matches);
    assert_eq!(run["payables_matched"], t.matches.len());
    assert_eq!(run["payables_unmatched"], t.payables - t.matches.len());

    // Exactly the injected exceptions, with their amounts.
    let (_, page) = get(
        &pool,
        &format!("/recon-runs/{run_id}/exceptions?limit=10000"),
    )
    .await;
    let mut exceptions = BTreeSet::new();
    for e in page["exceptions"].as_array().unwrap() {
        let kind = e["kind"].as_str().unwrap().to_owned();
        let identity = match kind.as_str() {
            "overdue_payable" | "payment_mismatch" => e["exception_key"]
                .as_str()
                .unwrap()
                .split_once(':')
                .unwrap()
                .1
                .to_owned(),
            _ => e["bank_ref"].as_str().unwrap().to_owned(),
        };
        assert!(
            e["payable_id"].is_i64() || kind == "unexplained_debit",
            "{e}"
        );
        exceptions.insert((kind, identity, e["delta_paise"].as_i64().unwrap()));
    }
    assert_eq!(exceptions, t.exceptions);
    assert_eq!(t.exceptions.len(), 16);
}

#[sqlx::test]
async fn a_second_run_keeps_the_exception_keys(pool: PgPool) {
    load(&pool).await;
    let keys = |page: Value| -> BTreeSet<String> {
        page["exceptions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["exception_key"].as_str().unwrap().to_owned())
            .collect()
    };
    let (_, first) = post_json(&pool, "/recon-runs", "{}").await;
    let (_, second) = post_json(&pool, "/recon-runs", "{}").await;
    let id = |run: &Value| run["id"].as_i64().unwrap();
    let (_, a) = get(&pool, &format!("/recon-runs/{}/exceptions", id(&first))).await;
    let (_, b) = get(&pool, &format!("/recon-runs/{}/exceptions", id(&second))).await;
    assert_eq!(keys(a), keys(b));
}

#[sqlx::test]
async fn payable_matches_page_and_filter_by_bank_date(pool: PgPool) {
    load(&pool).await;
    let (_, run) = post_json(&pool, "/recon-runs", "{}").await;
    let run_id = run["id"].as_i64().unwrap();
    let total = run["payables_matched"].as_i64().unwrap();
    let mut seen = 0;
    let mut after = String::new();
    loop {
        let cursor = if after.is_empty() {
            String::new()
        } else {
            format!("&after={after}")
        };
        let (status, page) = get(
            &pool,
            &format!("/matches?type=payable&run_id={run_id}&limit=25{cursor}"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        seen += page["matches"].as_array().unwrap().len() as i64;
        match page["next_after"].as_str() {
            Some(next) => after = next.to_owned(),
            None => break,
        }
    }
    assert_eq!(seen, total);

    let (_, october) = get(
        &pool,
        &format!("/matches?type=payable&run_id={run_id}&date_to=2026-10-31&limit=10000"),
    )
    .await;
    let rows = october["matches"].as_array().unwrap();
    assert!(!rows.is_empty() && (rows.len() as i64) < total);
    assert!(
        rows.iter()
            .all(|m| m["value_date"].as_str().unwrap() <= "2026-10-31")
    );
}
