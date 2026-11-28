//! Fehlertyp des Agents. Jede Variante entspricht einer `AgentErrorCode`-Klasse.

use opspulse_shared::{AgentError, AgentErrorCode};
use serde_json::Value;

use crate::exec::ExecError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    InvalidRequest(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{message}")]
    Validation {
        message: String,
        details: Option<Value>,
    },
    #[error("{0}")]
    Unsupported(String),
    #[error("{message}")]
    CommandFailed {
        message: String,
        details: Option<Value>,
    },
    #[error("{0}")]
    Timeout(String),
    #[error("{0}")]
    PayloadTooLarge(String),
    #[error("{0}")]
    Busy(String),
    #[error("{0}")]
    Internal(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self::Forbidden(msg.into())
    }

    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::InvalidRequest(msg.into())
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound(msg.into())
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self::Conflict(msg.into())
    }

    pub fn unsupported(msg: impl Into<String>) -> Self {
        Self::Unsupported(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }

    pub fn validation(msg: impl Into<String>, details: Value) -> Self {
        Self::Validation {
            message: msg.into(),
            details: Some(details),
        }
    }

    pub fn command_failed(msg: impl Into<String>, details: Option<Value>) -> Self {
        Self::CommandFailed {
            message: msg.into(),
            details,
        }
    }

    pub fn code(&self) -> AgentErrorCode {
        match self {
            Self::Forbidden(_) => AgentErrorCode::Forbidden,
            Self::InvalidRequest(_) => AgentErrorCode::InvalidRequest,
            Self::NotFound(_) => AgentErrorCode::NotFound,
            Self::Conflict(_) => AgentErrorCode::Conflict,
            Self::Validation { .. } => AgentErrorCode::ValidationFailed,
            Self::Unsupported(_) => AgentErrorCode::Unsupported,
            Self::CommandFailed { .. } => AgentErrorCode::CommandFailed,
            Self::Timeout(_) => AgentErrorCode::Timeout,
            Self::PayloadTooLarge(_) => AgentErrorCode::PayloadTooLarge,
            Self::Busy(_) => AgentErrorCode::Busy,
            Self::Internal(_) => AgentErrorCode::Internal,
        }
    }
}

impl From<Error> for AgentError {
    fn from(e: Error) -> Self {
        let code = e.code();
        let message = e.to_string();
        let details = match e {
            Error::Validation { details, .. } | Error::CommandFailed { details, .. } => details,
            _ => None,
        };
        let mut out = AgentError::new(code, message);
        out.details = details;
        out
    }
}

impl From<ExecError> for Error {
    fn from(e: ExecError) -> Self {
        match e {
            ExecError::NotInstalled(_) => Self::Unsupported(e.to_string()),
            ExecError::Timeout { .. } => Self::Timeout(e.to_string()),
            ExecError::Spawn { .. } | ExecError::Io { .. } => Self::Internal(e.to_string()),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound(e.to_string()),
            _ => Self::Internal(format!("i/o error: {e}")),
        }
    }
}

impl From<zbus::Error> for Error {
    fn from(e: zbus::Error) -> Self {
        match &e {
            zbus::Error::MethodError(name, desc, _) => {
                let desc = desc.clone().unwrap_or_default();
                match name.as_str() {
                    "org.freedesktop.systemd1.NoSuchUnit" => Self::NotFound(desc),
                    "org.freedesktop.DBus.Error.ServiceUnknown" => {
                        Self::Unsupported(format!("D-Bus service is not available: {desc}"))
                    }
                    "org.freedesktop.DBus.Error.AccessDenied" => {
                        Self::Forbidden(format!("D-Bus denied the call: {desc}"))
                    }
                    _ => Self::Internal(format!("D-Bus call failed ({name}): {desc}")),
                }
            }
            zbus::Error::InputOutput(_) | zbus::Error::Address(_) => {
                Self::Unsupported(format!("system bus is not reachable: {e}"))
            }
            _ => Self::Internal(format!("D-Bus error: {e}")),
        }
    }
}

impl From<zbus::fdo::Error> for Error {
    fn from(e: zbus::fdo::Error) -> Self {
        zbus::Error::from(e).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_to_wire_error() {
        let e: AgentError = Error::validation("bad", serde_json::json!({"output": "x"})).into();
        assert_eq!(e.code, AgentErrorCode::ValidationFailed);
        assert_eq!(e.message, "bad");
        assert!(e.details.is_some());
        let e: AgentError = Error::forbidden("no").into();
        assert_eq!(e.code, AgentErrorCode::Forbidden);
        assert!(e.details.is_none());
    }
}
