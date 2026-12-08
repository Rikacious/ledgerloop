//! `POST /payables` (idempotent on the bill key) and `GET /payables` (keyset paged).
//! See `crate::payables` and DOCUMENTATION §7.9.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::AppState;
use crate::error::ApiError;
use crate::payables::{self, NewPayable, PayablePage, Received};

const DEFAULT_PAGE: i64 = 100;
const MAX_PAGE: i64 = 1_000;

/// 201 created; 200 the same payable again (an outbox retry); 409 the bill exists with
/// different content (body names the fields and shows the stored payable); 422 invalid.
pub async fn create(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let new: NewPayable = serde_json::from_slice(&body)
        .map_err(|e| ApiError::Unprocessable(format!("invalid body: {e}")))?;
    payables::validate(&new).map_err(|problems| ApiError::Unprocessable(problems.join("; ")))?;
    Ok(match payables::receive(&state.pool, &new).await? {
        Received::Created(p) => {
            tracing::info!(id = p.id, invoice_no = %p.invoice_no, "payable received");
            (StatusCode::CREATED, Json(json!(p)))
        }
        Received::Duplicate(p) => (StatusCode::OK, Json(json!(p))),
        Received::Conflict(existing, fields) => {
            tracing::warn!(
                id = existing.id,
                ?fields,
                "payable conflicts with a stored bill"
            );
            (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "this bill (supplier GSTIN, financial year, invoice number) \
                              was already received with different content",
                    "differing_fields": fields,
                    "existing": existing,
                })),
            )
        }
    })
}

#[derive(Deserialize)]
pub struct ListParams {
    pub supplier_gstin: Option<String>,
    pub after_id: Option<i64>,
    /// Page size (default 100, max 1,000).
    pub limit: Option<i64>,
}

pub async fn list(
    State(state): State<AppState>,
    Query(params): Query<ListParams>,
) -> Result<Json<PayablePage>, ApiError> {
    let limit = params.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    Ok(Json(
        payables::list(
            &state.pool,
            params.supplier_gstin.as_deref(),
            params.after_id.unwrap_or(0),
            limit,
        )
        .await?,
    ))
}
