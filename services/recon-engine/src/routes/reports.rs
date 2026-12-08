//! `GET /matches` and `GET /reports/daily` (DOCUMENTATION §8).

use axum::Json;
use axum::extract::{Query, State};
use chrono::NaiveDate;
use serde::Deserialize;

use super::exceptions::run_or_latest;
use crate::AppState;
use crate::error::ApiError;
use crate::recon::reports::{self, DailyReport, DateRange, MatchPage};

const DEFAULT_PAGE: i64 = 1_000;
const MAX_PAGE: i64 = 10_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchParams {
    run_id: Option<i64>,
    /// `order` (orders ↔ payment lines) or `batch` (batches ↔ bank rows).
    #[serde(rename = "type")]
    kind: String,
    date_from: Option<NaiveDate>,
    date_to: Option<NaiveDate>,
    limit: Option<i64>,
    /// The previous page's `next_after`.
    after: Option<String>,
}

pub async fn matches(
    State(state): State<AppState>,
    Query(params): Query<MatchParams>,
) -> Result<Json<MatchPage>, ApiError> {
    let run_id = run_or_latest(&state, params.run_id).await?;
    let dates = DateRange {
        from: params.date_from,
        to: params.date_to,
    };
    let limit = params.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    let page = match params.kind.as_str() {
        "order" => {
            let after = match params.after.as_deref() {
                None => 0,
                Some(a) => a
                    .parse()
                    .map_err(|_| ApiError::Unprocessable(format!("invalid cursor {a:?}")))?,
            };
            reports::order_matches(&state.pool, run_id, dates, after, limit).await?
        }
        "batch" => {
            let after = params.after.as_deref().unwrap_or("");
            reports::batch_matches(&state.pool, run_id, dates, after, limit).await?
        }
        other => {
            return Err(ApiError::Unprocessable(format!(
                "unknown type {other:?}; expected order or batch"
            )));
        }
    };
    Ok(Json(page))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyParams {
    run_id: Option<i64>,
    /// One day; shorthand for date_from = date_to = date.
    date: Option<NaiveDate>,
    date_from: Option<NaiveDate>,
    date_to: Option<NaiveDate>,
}

pub async fn daily(
    State(state): State<AppState>,
    Query(params): Query<DailyParams>,
) -> Result<Json<DailyReport>, ApiError> {
    let run_id = run_or_latest(&state, params.run_id).await?;
    let dates = DateRange {
        from: params.date.or(params.date_from),
        to: params.date.or(params.date_to),
    };
    reports::daily(&state.pool, run_id, dates)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("run {run_id} not found")))
}
