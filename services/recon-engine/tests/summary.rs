//! `GET /summary`: whole-run totals for the dashboard (DOCUMENTATION §8). Checked against the
//! endpoints it summarises, on the committed `small` and `payments` fixtures.

mod common;

use axum::http::StatusCode;
use common::{fixture_in, get, import_set, patch_json, post_json, upload};
use serde_json::Value;
use sqlx::PgPool;

async fn new_run(pool: &PgPool) -> Value {
    let (status, run) = post_json(pool, "/recon-runs", "{}").await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    run
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or_else(|| panic!("not an integer: {v}"))
}

#[sqlx::test]
async fn no_run_yet_is_404(pool: PgPool) {
    let (status, body) = get(&pool, "/summary").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = get(&pool, "/summary?run_id=99").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[sqlx::test]
async fn totals_agree_with_the_run_and_the_daily_report(pool: PgPool) {
    import_set(&pool, "small").await;
    let run = new_run(&pool).await;
    let (status, s) = get(&pool, "/summary").await;
    assert_eq!(status, StatusCode::OK, "{s}");
    assert_eq!(s["run"]["id"], run["id"], "defaults to the latest run");

    // Match rates: the daily report's days, summed.
    let (_, daily) = get(&pool, "/reports/daily").await;
    for part in ["orders", "batches"] {
        for field in ["matched", "eligible"] {
            let summed: i64 = daily["days"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| int(&d[part][field]))
                .sum();
            assert_eq!(int(&s["match_rate"][part][field]), summed, "{part}.{field}");
        }
    }
    assert_eq!(
        int(&s["match_rate"]["orders"]["matched"]),
        int(&run["orders_matched"])
    );
    assert_eq!(
        int(&s["match_rate"]["batches"]["matched"]),
        int(&run["batches_matched"])
    );

    // Exceptions: every one of the run, by kind, all still open.
    let rows = s["exceptions"].as_array().unwrap();
    assert!(rows.iter().all(|r| r["status"] == "open"));
    let total: i64 = rows.iter().map(|r| int(&r["count"])).sum();
    assert_eq!(total, int(&run["exceptions_total"]));
    for r in rows {
        let kind = r["kind"].as_str().unwrap();
        assert_eq!(
            r["count"], run["exceptions_by_kind"][kind]["count"],
            "{kind}"
        );
        assert_eq!(
            r["delta_paise"], run["exceptions_by_kind"][kind]["delta_paise"],
            "{kind}"
        );
    }
    assert_eq!(s["at_risk"]["by_kind"], run["exceptions_by_kind"]);
    assert_eq!(int(&s["at_risk"]["count"]), total);
}

#[sqlx::test]
async fn a_resolved_exception_leaves_at_risk(pool: PgPool) {
    import_set(&pool, "small").await;
    new_run(&pool).await;
    let (_, before) = get(&pool, "/summary").await;
    let (_, page) = get(&pool, "/exceptions?kind=excess_fee&limit=1").await;
    let target = &page["exceptions"][0];
    let delta = int(&target["delta_paise"]);
    assert!(delta > 0);

    let (status, body) = patch_json(
        &pool,
        &format!("/exceptions/{}", target["id"]),
        r#"{"status": "resolved", "assignee": "asha"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (_, after) = get(&pool, "/summary").await;
    assert_eq!(
        int(&after["at_risk"]["count"]),
        int(&before["at_risk"]["count"]) - 1
    );
    assert_eq!(
        int(&after["at_risk"]["delta_paise"]),
        int(&before["at_risk"]["delta_paise"]) - delta
    );
    let resolved = after["exceptions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "excess_fee" && r["status"] == "resolved")
        .expect("a resolved excess_fee row");
    assert_eq!(int(&resolved["count"]), 1);
    assert_eq!(int(&resolved["delta_paise"]), delta);
    // The run's own totals don't move: they describe what the run found.
    assert_eq!(
        after["run"]["exceptions_by_kind"],
        before["run"]["exceptions_by_kind"]
    );
}

#[sqlx::test]
async fn payables_rate_counts_every_payable_the_run_saw(pool: PgPool) {
    upload(
        &pool,
        "payments",
        "bank",
        "bank_payments.csv",
        Some("ACC-PAY-01"),
    )
    .await;
    let bodies = String::from_utf8(fixture_in("payments", "payables.jsonl")).unwrap();
    for line in bodies.lines() {
        let (status, body) = post_json(&pool, "/payables", line).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let run = new_run(&pool).await;
    let (_, s) = get(&pool, "/summary").await;
    let p = &s["match_rate"]["payables"];
    assert_eq!(p["matched"], run["payables_matched"]);
    assert_eq!(
        int(&p["eligible"]),
        i64::try_from(bodies.lines().count()).unwrap()
    );
    assert!(int(&p["matched"]) > 0 && int(&p["matched"]) < int(&p["eligible"]));
}
