//! HTTP error responses. Every error is JSON `{"error": "..."}` with a fitting status.

use axum::Json;
use axum::extract::multipart::MultipartError;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::importer::ImportError;
use crate::recon::store::RunError;
use crate::recon::workflow::WorkflowError;

#[derive(Debug)]
pub enum ApiError {
    /// The request itself is malformed (e.g. a missing multipart field).
    BadRequest(String),
    /// Well-formed request, but the content can't be accepted (wrong file kind, bad header).
    Unprocessable(String),
    NotFound(String),
    /// Status chosen by axum, e.g. 413 when the upload exceeds the body limit.
    Multipart(StatusCode, String),
    Internal(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            Self::Unprocessable(m) => (StatusCode::UNPROCESSABLE_ENTITY, m),
            Self::NotFound(m) => (StatusCode::NOT_FOUND, m),
            Self::Multipart(status, m) => (status, m),
            Self::Internal(m) => {
                // Details go to the log, not to the client.
                tracing::error!(error = %m, "internal error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal error".to_owned(),
                )
            }
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

impl From<MultipartError> for ApiError {
    fn from(e: MultipartError) -> Self {
        Self::Multipart(e.status(), e.body_text())
    }
}

impl From<ImportError> for ApiError {
    fn from(e: ImportError) -> Self {
        match e {
            ImportError::File(_) | ImportError::Invalid(_) => Self::Unprocessable(e.to_string()),
            ImportError::Db(_) | ImportError::Task(_) => Self::Internal(e.to_string()),
        }
    }
}

impl From<RunError> for ApiError {
    fn from(e: RunError) -> Self {
        match e {
            RunError::Invalid(_) => Self::Unprocessable(e.to_string()),
            RunError::Db(_) | RunError::Task(_) => Self::Internal(e.to_string()),
        }
    }
}

impl From<WorkflowError> for ApiError {
    fn from(e: WorkflowError) -> Self {
        match e {
            WorkflowError::NotFound(m) => Self::NotFound(m),
            WorkflowError::Invalid(m) => Self::Unprocessable(m),
            WorkflowError::Db(e) => Self::Internal(e.to_string()),
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(e.to_string())
    }
}
