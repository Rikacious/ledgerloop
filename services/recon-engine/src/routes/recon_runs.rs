//! `POST /recon-runs`, `GET /recon-runs/{id}` and `GET /recon-runs/{id}/exceptions`.
//!
//! `POST /recon-runs` runs synchronously inside the request: a shortcut for development and
//! tests. The production path is `POST /reconciliations`, which queues a background job that
//! calls the same [`store::run`](crate::recon::store::run).

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::NaiveDate;
use serde::Deserialize;

use crate::AppState;
use crate::error::ApiError;
use crate::recon::model::ExceptionKind;
use crate::recon::store::{self, ExceptionPage, RunSummary};

const DEFAULT_PAGE: i64 = 1_000;
const MAX_PAGE: i64 = 10_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateBody {
    /// IST business day to judge "overdue" against; defaults to the latest bank date.
    as_of: Option<NaiveDate>,
}

/// Body is optional: none, `{}` or `{"as_of": "YYYY-MM-DD"}`. Taken as raw bytes so an empty
/// body (e.g. `curl -X POST`) needs no Content-Type.
pub async fn create(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<(StatusCode, Json<RunSummary>), ApiError> {
    let as_of = if body.iter().all(u8::is_ascii_whitespace) {
        None
    } else {
        serde_json::from_slice::<CreateBody>(&body)
            .map_err(|e| ApiError::Unprocessable(format!("invalid body: {e}")))?
            .as_of
    };
    let summary = store::run(&state.pool, as_of, None).await?;
    Ok((StatusCode::CREATED, Json(summary)))
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<RunSummary>, ApiError> {
    store::get_run(&state.pool, id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("run {id} not found")))
}

#[derive(Deserialize)]
pub struct ExceptionParams {
    kind: Option<String>,
    /// Page size (default 1,000, max 10,000).
    limit: Option<i64>,
    /// Return exceptions with an id greater than this (the previous page's `next_after_id`).
    after_id: Option<i64>,
}

pub async fn exceptions(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(params): Query<ExceptionParams>,
) -> Result<Json<ExceptionPage>, ApiError> {
    let kind = params
        .kind
        .as_deref()
        .map(str::parse::<ExceptionKind>)
        .transpose()
        .map_err(ApiError::Unprocessable)?;
    let limit = params.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    store::list_exceptions(&state.pool, id, kind, params.after_id.unwrap_or(0), limit)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("run {id} not found")))
}
