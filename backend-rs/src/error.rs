use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::fmt::Display;

/// An error response with an exact JSON body.
///
/// The API has two error shapes, both kept for client compatibility:
/// `{ success: false, message }` from most handlers, and a bare
/// `{ message }` from several dog/message/review handlers.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub body: Value,
}

pub type ApiResult<T = Response> = Result<T, ApiError>;

pub const NOT_AUTHORIZED: &str = "Not authorized to access this route";

impl ApiError {
    /// `{ success: false, message }`
    pub fn fail(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            body: json!({ "success": false, "message": message.into() }),
        }
    }

    /// `{ message }` with no `success` flag
    pub fn bare(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            body: json!({ "message": message.into() }),
        }
    }

    pub fn unauthorized() -> Self {
        Self::fail(StatusCode::UNAUTHORIZED, NOT_AUTHORIZED)
    }

    /// Mirrors the Express catch-all error handler: the real message outside
    /// production, a generic one in production
    pub fn unexpected(status: StatusCode, err: impl Display, is_production: bool) -> Self {
        let message = if is_production {
            "An unexpected error occurred".to_string()
        } else {
            err.to_string()
        };
        Self::fail(status, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

/// Logs an unexpected failure and converts it into a handler's generic 500.
/// Equivalent to the `catch (error) { logger.error(...); res.status(500)... }`
/// blocks in the Express controllers.
pub trait OrFail<T> {
    fn or_fail(self, message: &'static str) -> Result<T, ApiError>;
}

impl<T, E: Display> OrFail<T> for Result<T, E> {
    fn or_fail(self, message: &'static str) -> Result<T, ApiError> {
        self.map_err(|err| {
            tracing::error!(error = %err, "{message}");
            ApiError::fail(StatusCode::INTERNAL_SERVER_ERROR, message)
        })
    }
}

/// Error raised when a request value has a type the database layer would
/// reject (Prisma threw on these, which surfaced as the handler's 500)
#[derive(Debug)]
pub struct InvalidInput(pub String);

impl Display for InvalidInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid input: {}", self.0)
    }
}

impl std::error::Error for InvalidInput {}
