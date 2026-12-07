//! `POST /imports` (multipart upload) and `GET /imports/{id}`.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;

use crate::AppState;
use crate::error::ApiError;
use crate::importer::{self, ImportSummary, NewImport};
use crate::ingest::ImportKind;

const MAX_ERROR_LIMIT: i64 = 10_000;

/// Multipart fields: `kind` (orders | settlements | bank), `file`, and `account_ref`
/// (bank only). Returns 201 for a new import, 200 when the same file was imported before.
pub async fn create(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<(StatusCode, Json<ImportSummary>), ApiError> {
    let mut kind: Option<String> = None;
    let mut account_ref: Option<String> = None;
    let mut file: Option<(String, Bytes)> = None;

    while let Some(field) = multipart.next_field().await? {
        match field.name() {
            Some("kind") => kind = Some(field.text().await?.trim().to_owned()),
            Some("account_ref") => {
                account_ref = Some(field.text().await?.trim().to_owned()).filter(|s| !s.is_empty());
            }
            Some("file") => {
                let name = field.file_name().unwrap_or("upload.csv").to_owned();
                file = Some((name, field.bytes().await?));
            }
            _ => {} // ignore unknown fields
        }
    }

    let kind: ImportKind = kind
        .ok_or_else(|| ApiError::BadRequest("missing multipart field `kind`".into()))?
        .parse()
        .map_err(ApiError::Unprocessable)?;
    let (file_name, bytes) =
        file.ok_or_else(|| ApiError::BadRequest("missing multipart field `file`".into()))?;

    let summary = importer::import_file(
        &state.pool,
        NewImport {
            kind,
            file_name,
            account_ref,
            bytes,
        },
    )
    .await?;
    let status = if summary.duplicate_file {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(summary)))
}

#[derive(Deserialize)]
pub struct GetParams {
    /// How many row errors to return (default 100, max 10,000).
    limit: Option<i64>,
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(params): Query<GetParams>,
) -> Result<Json<ImportSummary>, ApiError> {
    let limit = params
        .limit
        .unwrap_or(importer::RESPONSE_ERROR_LIMIT)
        .clamp(0, MAX_ERROR_LIMIT);
    importer::get_import(&state.pool, id, limit)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::NotFound(format!("import {id} not found")))
}
