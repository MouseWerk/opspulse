//! Einheitliche API-Fehler.
//!
//! Jede Fehlerantwort hat die Form
//! `{"error": {"code": "...", "message": "...", "details": ...}}`.
//! `code` ist stabil und für das Frontend gedacht, `message` für Menschen.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opspulse_shared::{AgentError, AgentErrorCode};
use serde_json::{Value, json};

use crate::agent::AgentCallError;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),
    #[error("authentication required")]
    Unauthorized,
    #[error("{0}")]
    Forbidden(String),
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("{message}")]
    Validation {
        message: String,
        details: Option<Value>,
    },
    #[error("too many requests, try again later")]
    TooManyRequests,
    #[error("payload too large")]
    PayloadTooLarge,
    #[error("OpsPulse runs in read-only mode")]
    ReadOnly,
    #[error("password change required")]
    PasswordChangeRequired,
    #[error("{0}")]
    Unavailable(String),
    #[error(transparent)]
    Agent(#[from] AgentCallError),
    #[error("database error")]
    Database(#[from] sqlx::Error),
    #[error("internal error")]
    Internal(#[from] anyhow::Error),
}

pub type ApiResult<T> = Result<T, ApiError>;

impl From<axum::extract::rejection::JsonRejection> for ApiError {
    fn from(r: axum::extract::rejection::JsonRejection) -> Self {
        Self::BadRequest(r.body_text())
    }
}

impl From<axum::extract::rejection::QueryRejection> for ApiError {
    fn from(r: axum::extract::rejection::QueryRejection) -> Self {
        Self::BadRequest(r.body_text())
    }
}

impl From<axum::extract::rejection::PathRejection> for ApiError {
    fn from(r: axum::extract::rejection::PathRejection) -> Self {
        Self::BadRequest(r.body_text())
    }
}

impl From<opspulse_shared::NameError> for ApiError {
    fn from(e: opspulse_shared::NameError) -> Self {
        Self::BadRequest(e.to_string())
    }
}

/// JSON-Body mit API-Fehlerformat bei ungültiger Eingabe.
#[derive(Debug, Clone, Copy, Default, axum::extract::FromRequest)]
#[from_request(via(axum::Json), rejection(ApiError))]
pub struct ApiJson<T>(pub T);

/// Query-Parameter mit API-Fehlerformat.
#[derive(Debug, Clone, Copy, Default, axum::extract::FromRequestParts)]
#[from_request(via(axum::extract::Query), rejection(ApiError))]
pub struct ApiQuery<T>(pub T);

/// Pfad-Parameter mit API-Fehlerformat.
#[derive(Debug, Clone, Copy, axum::extract::FromRequestParts)]
#[from_request(via(axum::extract::Path), rejection(ApiError))]
pub struct ApiPath<T>(pub T);

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::BadRequest(msg.into())
    }

    pub fn validation(msg: impl Into<String>) -> Self {
        Self::Validation {
            message: msg.into(),
            details: None,
        }
    }

    fn parts(&self) -> (StatusCode, &'static str, String, Option<Value>) {
        match self {
            Self::BadRequest(m) => (StatusCode::BAD_REQUEST, "bad_request", m.clone(), None),
            Self::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                self.to_string(),
                None,
            ),
            Self::Forbidden(m) => (StatusCode::FORBIDDEN, "forbidden", m.clone(), None),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found", self.to_string(), None),
            Self::Conflict(m) => (StatusCode::CONFLICT, "conflict", m.clone(), None),
            Self::Validation { message, details } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "validation_failed",
                message.clone(),
                details.clone(),
            ),
            Self::TooManyRequests => (
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                self.to_string(),
                None,
            ),
            Self::PayloadTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                self.to_string(),
                None,
            ),
            Self::ReadOnly => (StatusCode::FORBIDDEN, "read_only", self.to_string(), None),
            Self::PasswordChangeRequired => (
                StatusCode::FORBIDDEN,
                "password_change_required",
                self.to_string(),
                None,
            ),
            Self::Unavailable(m) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                m.clone(),
                None,
            ),
            Self::Agent(e) => agent_parts(e),
            Self::Database(_) | Self::Internal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal error".into(),
                None,
            ),
        }
    }
}

fn agent_parts(e: &AgentCallError) -> (StatusCode, &'static str, String, Option<Value>) {
    match e {
        AgentCallError::Unavailable(m) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "agent_unavailable",
            format!("host agent is not reachable: {m}"),
            None,
        ),
        AgentCallError::Protocol(m) => (StatusCode::BAD_GATEWAY, "agent_protocol", m.clone(), None),
        AgentCallError::Timeout => (
            StatusCode::GATEWAY_TIMEOUT,
            "agent_timeout",
            "host agent did not answer in time".into(),
            None,
        ),
        AgentCallError::Remote(AgentError {
            code,
            message,
            details,
        }) => {
            let (status, code) = match code {
                AgentErrorCode::InvalidRequest => (StatusCode::BAD_REQUEST, "invalid_request"),
                AgentErrorCode::Forbidden => (StatusCode::FORBIDDEN, "agent_forbidden"),
                AgentErrorCode::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                AgentErrorCode::Conflict => (StatusCode::CONFLICT, "conflict"),
                AgentErrorCode::ValidationFailed => {
                    (StatusCode::UNPROCESSABLE_ENTITY, "validation_failed")
                }
                AgentErrorCode::Unsupported => (StatusCode::NOT_IMPLEMENTED, "unsupported"),
                AgentErrorCode::PayloadTooLarge => {
                    (StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large")
                }
                AgentErrorCode::Busy => (StatusCode::SERVICE_UNAVAILABLE, "agent_busy"),
                AgentErrorCode::Timeout => (StatusCode::GATEWAY_TIMEOUT, "agent_timeout"),
                AgentErrorCode::VersionMismatch => {
                    (StatusCode::BAD_GATEWAY, "agent_version_mismatch")
                }
                AgentErrorCode::CommandFailed => (StatusCode::BAD_GATEWAY, "command_failed"),
                AgentErrorCode::Internal | AgentErrorCode::Unknown => {
                    (StatusCode::BAD_GATEWAY, "agent_error")
                }
            };
            (status, code, message.clone(), details.clone())
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message, details) = self.parts();
        if status.is_server_error() {
            match &self {
                Self::Database(e) => tracing::error!(error = %e, "database error"),
                Self::Internal(e) => tracing::error!(error = ?e, "internal error"),
                other => tracing::warn!(error = %other, code, "request failed"),
            }
        }
        let mut body = json!({ "error": { "code": code, "message": message } });
        if let Some(d) = details {
            body["error"]["details"] = d;
        }
        (status, Json(body)).into_response()
    }
}
