//! Exception workflow, matches and the daily report, end to end through the router on the
//! committed `small` fixture (DOCUMENTATION §7.5, §8).

mod common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::{get, import_set, patch_json, patch_json_as, post_json};
use serde_json::Value;
use sqlx::PgPool;

async fn new_run(pool: &PgPool) -> Value {
    let (status, run) = post_json(pool, "/recon-runs", "").await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    run
}

/// Every item of a paged list endpoint; `cursor` names the response field holding the next
/// cursor and `param` the query parameter it goes back in.
async fn all_pages(pool: &PgPool, uri: &str, list: &str, cursor: &str, param: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut next: Option<String> = None;
    loop {
        let sep = if uri.contains('?') { '&' } else { '?' };
        let page_uri = match &next {
            None => uri.to_owned(),
            Some(c) => format!("{uri}{sep}{param}={c}"),
        };
        let (status, page) = get(pool, &page_uri).await;
        assert_eq!(status, StatusCode::OK, "{page_uri}: {page}");
        out.extend(page[list].as_array().unwrap().iter().cloned());
        next = match &page[cursor] {
            Value::Null => return out,
            Value::String(s) => Some(s.clone()),
            v => Some(v.to_string()),
        };
    }
}

fn first_of_kind(list: &[Value], kind: &str) -> Value {
    list.iter().find(|e| e["kind"] == kind).unwrap().clone()
}

#[sqlx::test]
async fn a_resolved_status_survives_the_next_run(pool: PgPool) {
    import_set(&pool, "small").await;
    let first = new_run(&pool).await;
    let (_, page) = get(&pool, "/exceptions").await;
    assert_eq!(page["run_id"], first["id"], "defaults to the latest run");
    let exceptions = page["exceptions"].as_array().unwrap();
    assert!(exceptions.iter().all(|e| e["status"] == "open"));
    let target = first_of_kind(exceptions, "excess_fee");

    let (status, changed) = patch_json(
        &pool,
        &format!("/exceptions/{}", target["id"]),
        r#"{"status": "resolved", "assignee": "asha", "note": "gateway refunded the fee"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["status"], "resolved");
    assert_eq!(changed["assignee"], "asha");

    // A new run writes new exception rows; the status follows the key.
    let second = new_run(&pool).await;
    let (_, resolved) = get(&pool, "/exceptions?status=resolved").await;
    assert_eq!(resolved["run_id"], second["id"]);
    let resolved = resolved["exceptions"].as_array().unwrap();
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0]["exception_key"], target["exception_key"]);
    assert_ne!(resolved[0]["id"], target["id"]);
    assert_eq!(resolved[0]["assignee"], "asha");

    let open = all_pages(
        &pool,
        "/exceptions?status=open&limit=7",
        "exceptions",
        "next_after_id",
        "after_id",
    )
    .await;
    assert_eq!(
        open.len() as i64,
        second["exceptions_total"].as_i64().unwrap() - 1
    );
    // Several statuses, comma-separated: any of them matches.
    let either = all_pages(
        &pool,
        "/exceptions?status=open,resolved&limit=7",
        "exceptions",
        "next_after_id",
        "after_id",
    )
    .await;
    assert_eq!(either.len(), open.len() + 1);
    let (_, at_risk) = get(&pool, "/exceptions?status=in_review,resolved").await;
    assert_eq!(at_risk["exceptions"].as_array().unwrap().len(), 1);
    // The run-scoped list joins the same state.
    let (_, old) = get(
        &pool,
        &format!("/recon-runs/{}/exceptions?status=resolved", first["id"]),
    )
    .await;
    assert_eq!(old["exceptions"][0]["id"], target["id"]);
}

#[sqlx::test]
async fn every_change_is_recorded_in_the_history(pool: PgPool) {
    import_set(&pool, "small").await;
    new_run(&pool).await;
    let (_, page) = get(&pool, "/exceptions?kind=missing_settlement&limit=1").await;
    let id = page["exceptions"][0]["id"].as_i64().unwrap();
    let uri = format!("/exceptions/{id}");

    patch_json(
        &pool,
        &uri,
        r#"{"status": "in_review", "assignee": "ravi"}"#,
    )
    .await;
    patch_json(&pool, &uri, r#"{"note": "asked the gateway for the UTR"}"#).await;
    let (_, last) = patch_json(&pool, &uri, r#"{"status": "ignored", "assignee": ""}"#).await;
    assert_eq!(last["status"], "ignored");
    assert!(last["assignee"].is_null(), "an empty assignee clears it");

    let (status, history) = get(&pool, &format!("{uri}/events")).await;
    assert_eq!(status, StatusCode::OK);
    let steps: Vec<(String, String, Value, Value)> = history["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["from_status"].as_str().unwrap().to_owned(),
                e["to_status"].as_str().unwrap().to_owned(),
                e["assignee"].clone(),
                e["note"].clone(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        vec![
            (
                "open".into(),
                "in_review".into(),
                "ravi".into(),
                Value::Null
            ),
            (
                "in_review".into(),
                "in_review".into(),
                "ravi".into(),
                "asked the gateway for the UTR".into()
            ),
            (
                "in_review".into(),
                "ignored".into(),
                Value::Null,
                Value::Null
            ),
        ]
    );
}

#[sqlx::test]
async fn invalid_changes_and_filters_are_rejected(pool: PgPool) {
    let (status, _) = get(&pool, "/exceptions").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no run yet");

    import_set(&pool, "small").await;
    new_run(&pool).await;
    let (_, page) = get(&pool, "/exceptions?limit=1").await;
    let uri = format!("/exceptions/{}", page["exceptions"][0]["id"]);
    for body in [r#"{"status": "done"}"#, "{}", r#"{"state": "resolved"}"#] {
        let (status, json) = patch_json(&pool, &uri, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {json}");
    }
    let (status, _) = patch_json(&pool, "/exceptions/999999", r#"{"status": "resolved"}"#).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get(&pool, "/exceptions?status=done").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = get(&pool, "/exceptions?status=open,done").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM exception_events")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(events, 0, "rejected changes leave no trace");
}

#[sqlx::test]
async fn matches_page_through_every_match(pool: PgPool) {
    import_set(&pool, "small").await;
    let run = new_run(&pool).await;

    let orders = all_pages(
        &pool,
        "/matches?type=order&limit=50",
        "matches",
        "next_after",
        "after",
    )
    .await;
    assert_eq!(orders.len() as i64, run["orders_matched"].as_i64().unwrap());
    let ids: BTreeSet<i64> = orders.iter().map(|m| m["id"].as_i64().unwrap()).collect();
    assert_eq!(ids.len(), orders.len());

    let batches = all_pages(
        &pool,
        "/matches?type=batch&limit=4",
        "matches",
        "next_after",
        "after",
    )
    .await;
    assert_eq!(
        batches.len() as i64,
        run["batches_matched"].as_i64().unwrap()
    );

    let day = orders[0]["business_date"].as_str().unwrap().to_owned();
    let one_day = all_pages(
        &pool,
        &format!("/matches?type=order&date_from={day}&date_to={day}"),
        "matches",
        "next_after",
        "after",
    )
    .await;
    assert!(!one_day.is_empty());
    assert!(one_day.iter().all(|m| m["business_date"] == day.as_str()));

    let (status, _) = get(&pool, "/matches?type=bank").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn the_daily_report_adds_up_to_the_run(pool: PgPool) {
    import_set(&pool, "small").await;
    let run = new_run(&pool).await;
    let (status, report) = get(&pool, "/reports/daily").await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let days = report["days"].as_array().unwrap();
    let sum = |f: &dyn Fn(&Value) -> i64| days.iter().map(f).sum::<i64>();

    assert_eq!(
        sum(&|d| d["orders"]["matched"].as_i64().unwrap()),
        run["orders_matched"].as_i64().unwrap()
    );
    assert_eq!(
        sum(&|d| d["batches"]["matched"].as_i64().unwrap()),
        run["batches_matched"].as_i64().unwrap()
    );
    // Every order that can be judged is eligible; the fixture's last days are not yet due.
    let eligible = sum(&|d| d["orders"]["eligible"].as_i64().unwrap());
    assert!(eligible <= 600 && eligible >= run["orders_matched"].as_i64().unwrap());
    // Nothing is resolved yet, so everything raised is at risk.
    let all_delta: i64 = run["exceptions_by_kind"]
        .as_object()
        .unwrap()
        .values()
        .map(|k| k["delta_paise"].as_i64().unwrap())
        .sum();
    assert_eq!(sum(&|d| d["at_risk_paise"].as_i64().unwrap()), all_delta);
    assert!(
        days.iter().all(
            |d| d["auto_match_rate"].is_null() || d["auto_match_rate"].as_f64().unwrap() <= 1.0
        )
    );

    // Resolving an exception takes it out of the ₹ at risk on its day.
    let (_, page) = get(&pool, "/exceptions?kind=missing_settlement&limit=1").await;
    let target = &page["exceptions"][0];
    let day = target["business_date"].as_str().unwrap().to_owned();
    let at_risk = |r: &Value| r["days"][0]["at_risk_paise"].as_i64().unwrap();
    let (_, before) = get(&pool, &format!("/reports/daily?date={day}")).await;
    assert_eq!(before["days"].as_array().unwrap().len(), 1);
    patch_json(
        &pool,
        &format!("/exceptions/{}", target["id"]),
        r#"{"status": "resolved"}"#,
    )
    .await;
    let (_, after) = get(&pool, &format!("/reports/daily?date={day}")).await;
    assert_eq!(
        at_risk(&before) - at_risk(&after),
        target["delta_paise"].as_i64().unwrap()
    );
}

#[sqlx::test]
async fn each_event_records_who_made_the_change(pool: PgPool) {
    import_set(&pool, "small").await;
    new_run(&pool).await;
    let (_, page) = get(&pool, "/exceptions?kind=missing_settlement&limit=1").await;
    let id = page["exceptions"][0]["id"].as_i64().unwrap();
    let uri = format!("/exceptions/{id}");

    // No name anywhere: recorded as nobody.
    patch_json(&pool, &uri, r#"{"note": "first look"}"#).await;
    // A direct API caller names itself in the body.
    patch_json(
        &pool,
        &uri,
        r#"{"status": "in_review", "reviewer": "ravi"}"#,
    )
    .await;
    // Through the dashboard, the signed-in user wins over a name in the body.
    let (status, changed) = patch_json_as(
        &pool,
        &uri,
        r#"{"status": "resolved", "reviewer": "someone-else"}"#,
        Some("asha"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");

    let (_, history) = get(&pool, &format!("{uri}/events")).await;
    let actors: Vec<Value> = history["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["actor"].clone())
        .collect();
    assert_eq!(actors, [Value::Null, "ravi".into(), "asha".into()]);

    // A reviewer alone changes nothing; an empty or overlong one is refused.
    for body in [
        r#"{"reviewer": "ravi"}"#.to_owned(),
        r#"{"note": "x", "reviewer": "  "}"#.to_owned(),
        format!(r#"{{"note": "x", "reviewer": "{}"}}"#, "r".repeat(101)),
    ] {
        let (status, _) = patch_json(&pool, &uri, &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let (status, _) = patch_json_as(&pool, &uri, r#"{"note": "x"}"#, Some("")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, history) = get(&pool, &format!("{uri}/events")).await;
    assert_eq!(history["events"].as_array().unwrap().len(), 3);
}
