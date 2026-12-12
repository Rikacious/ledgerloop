//! `POST /recon-runs`, `GET /recon-runs`, `GET /recon-runs/{id}` and
//! `GET /recon-runs/{id}/exceptions`.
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

use super::exceptions::{self, list_page};
use crate::AppState;
use crate::error::ApiError;
use crate::recon::store::{self, ExceptionPage, RunPage, RunSummary};

const DEFAULT_PAGE: i64 = 25;
const MAX_PAGE: i64 = 100;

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

#[derive(Deserialize)]
pub struct ListParams {
    /// Return runs older than this id (the previous page's `next_before_id`).
    before_id: Option<i64>,
    /// Page size (default 25, max 100).
    limit: Option<i64>,
}

/// `GET /recon-runs`: recent runs of every status, newest first.
pub async fn list(
    State(state): State<AppState>,
    Query(params): Query<ListParams>,
) -> Result<Json<RunPage>, ApiError> {
    let limit = params.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    Ok(Json(
        store::list_runs(&state.pool, params.before_id, limit).await?,
    ))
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

/// Same filters and paging as `GET /exceptions` (`run_id` is ignored here: it's in the
/// path).
pub async fn exceptions(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(params): Query<exceptions::ListParams>,
) -> Result<Json<ExceptionPage>, ApiError> {
    list_page(&state, id, &params).await
}
