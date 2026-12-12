//! `GET /exceptions`, `PATCH /exceptions/{id}`, `GET /exceptions/{id}/events`.
//! The exception workflow is described in DOCUMENTATION §7.5.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;

use crate::AppState;
use crate::error::ApiError;
use crate::recon::model::ExceptionKind;
use crate::recon::store::{self, ExceptionFilter, ExceptionPage, StoredException};
use crate::recon::workflow::{self, Change, History};

const DEFAULT_PAGE: i64 = 1_000;
const MAX_PAGE: i64 = 10_000;

/// Query parameters shared by `GET /exceptions` and `GET /recon-runs/{id}/exceptions`.
#[derive(Deserialize)]
pub struct ListParams {
    /// Only for `GET /exceptions`; defaults to the latest succeeded run.
    pub run_id: Option<i64>,
    pub kind: Option<String>,
    /// Workflow status: open, in_review, resolved, ignored; several separated by commas
    /// (`open,in_review` is everything still at risk).
    pub status: Option<String>,
    /// Page size (default 1,000, max 10,000).
    pub limit: Option<i64>,
    /// Return exceptions with an id greater than this (the previous page's `next_after_id`).
    pub after_id: Option<i64>,
}

/// Validates the filters and lists one page of `run_id`'s exceptions.
pub async fn list_page(
    state: &AppState,
    run_id: i64,
    params: &ListParams,
) -> Result<Json<ExceptionPage>, ApiError> {
    let kind = params
        .kind
        .as_deref()
        .map(str::parse::<ExceptionKind>)
        .transpose()
        .map_err(ApiError::Unprocessable)?;
    let statuses = params
        .status
        .as_deref()
        .map(|list| {
            list.split(',')
                .map(|s| workflow::check_status(s).map(|()| s.to_owned()))
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()
        .map_err(ApiError::Unprocessable)?;
    let filter = ExceptionFilter { kind, statuses };
    let limit = params.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    store::list_exceptions(
        &state.pool,
        run_id,
        &filter,
        params.after_id.unwrap_or(0),
        limit,
    )
    .await?
    .map(Json)
    .ok_or_else(|| ApiError::NotFound(format!("run {run_id} not found")))
}

/// `run_id`, or the latest succeeded run (404 if there is none yet).
pub async fn run_or_latest(state: &AppState, run_id: Option<i64>) -> Result<i64, ApiError> {
    match run_id {
        Some(id) => Ok(id),
        None => store::latest_succeeded_run(&state.pool)
            .await?
            .ok_or_else(|| ApiError::NotFound("no succeeded reconciliation run yet".into())),
    }
}

pub async fn list(
    State(state): State<AppState>,
    Query(params): Query<ListParams>,
) -> Result<Json<ExceptionPage>, ApiError> {
    let run_id = run_or_latest(&state, params.run_id).await?;
    list_page(&state, run_id, &params).await
}

/// The header the dashboard's nginx sets to the signed-in user, overwriting any value the
/// browser sent (decision 42).
pub const REVIEWER_HEADER: &str = "x-reviewer";

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Json(mut change): Json<Change>,
) -> Result<Json<StoredException>, ApiError> {
    // The signed-in user wins over a name in the body, so a dashboard user can't record
    // someone else. A caller without the proxy (the API directly) names itself in the body.
    if let Some(reviewer) = headers.get(REVIEWER_HEADER) {
        let reviewer = reviewer
            .to_str()
            .map_err(|_| ApiError::Unprocessable("X-Reviewer is not valid text".into()))?;
        change.reviewer = Some(reviewer.to_owned());
    }
    Ok(Json(workflow::update(&state.pool, id, change).await?))
}

pub async fn events(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<History>, ApiError> {
    workflow::history(&state.pool, id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("exception {id} not found")))
}
