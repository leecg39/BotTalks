use thiserror::Error;

#[derive(Debug, Error)]
#[error("{message}")]
pub struct CoreError {
    pub status: u16,
    pub message: String,
    pub code: Option<String>,
}

impl CoreError {
    pub fn bad(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            message: message.into(),
            code: None,
        }
    }

    pub fn with_status(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: None,
        }
    }

    pub fn with_code(status: u16, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: Some(code.into()),
        }
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::with_status(401, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::with_status(403, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::with_status(404, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::with_status(409, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::with_status(500, message)
    }
}

pub type CoreResult<T> = Result<T, CoreError>;
