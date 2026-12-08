//! `POST /reconciliations` (queue a reconciliation job) and `GET /jobs/{id}`.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::AppState;
use crate::error::ApiError;
use crate::jobs::queue::{self, JobView, KIND_RECONCILE};
use crate::jobs::worker::ReconcilePayload;

/// Body is optional, as for `POST /recon-runs`: none, `{}` or `{"as_of": "YYYY-MM-DD"}`.
/// Returns `202 Accepted` with the job id; poll `GET /jobs/{id}` for the outcome.
pub async fn create_reconciliation(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let payload: Value = if body.iter().all(u8::is_ascii_whitespace) {
        json!({})
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::Unprocessable(format!("invalid body: {e}")))?
    };
    // Validate now, so a bad request is a 422 here rather than a failed job later.
    serde_json::from_value::<ReconcilePayload>(payload.clone())
        .map_err(|e| ApiError::Unprocessable(format!("invalid body: {e}")))?;
    let id = queue::enqueue(
        &state.pool,
        KIND_RECONCILE,
        &payload,
        state.job_max_attempts,
    )
    .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "job_id": id, "status": "queued" })),
    ))
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<JobView>, ApiError> {
    queue::get(&state.pool, id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("job {id} not found")))
}
