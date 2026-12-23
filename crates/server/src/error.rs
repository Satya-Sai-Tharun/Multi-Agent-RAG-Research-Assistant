use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};

/// What a client may be told. Details go to the log, never into the response.
#[derive(Debug)]
pub enum AppError {
    Invalid(&'static str),
    Unauthenticated,
    WrongCredentials,
    WrongOrigin,
    Forbidden,
    NotFound,
    SetupDone,
    Duplicate,
    NotFailed,
    TooLarge,
    DatabaseUnavailable(sqlx::Error),
    Internal(anyhow::Error),
}

/// Attached to the response; `api::request_context` turns it into the body,
/// because only that layer knows the request ID.
#[derive(Clone, Copy)]
pub struct Problem {
    pub code: &'static str,
    pub title: &'static str,
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        match error {
            sqlx::Error::Io(_)
            | sqlx::Error::Tls(_)
            | sqlx::Error::PoolTimedOut
            | sqlx::Error::PoolClosed => Self::DatabaseUnavailable(error),
            other => Self::Internal(other.into()),
        }
    }
}

impl From<anyhow::Error> for AppError {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, title) = match self {
            Self::Invalid(title) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", title),
            Self::Unauthenticated => (
                StatusCode::UNAUTHORIZED,
                "unauthenticated",
                "Sign in to continue.",
            ),
            Self::WrongCredentials => (
                StatusCode::UNAUTHORIZED,
                "wrong_credentials",
                "The email or password is wrong.",
            ),
            Self::WrongOrigin => (
                StatusCode::FORBIDDEN,
                "wrong_origin",
                "This request did not come from the application's own address.",
            ),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "Your role does not allow this.",
            ),
            Self::Duplicate => (
                StatusCode::CONFLICT,
                "duplicate",
                "This document has already been added.",
            ),
            Self::NotFailed => (
                StatusCode::CONFLICT,
                "not_failed",
                "Only a failed document can be retried.",
            ),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "The file is larger than 50 MB.",
            ),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found", "Not found."),
            Self::SetupDone => (
                StatusCode::CONFLICT,
                "setup_done",
                "The owner account already exists.",
            ),
            Self::DatabaseUnavailable(error) => {
                tracing::error!(%error, "database unavailable");
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "database_unavailable",
                    "The database is not reachable. Try again shortly.",
                )
            }
            Self::Internal(error) => {
                // Display, not Debug: a Postgres error's Debug output can include row values.
                tracing::error!(error = %format!("{error:#}"), "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "Something went wrong on the server.",
                )
            }
        };
        let mut response = status.into_response();
        response.extensions_mut().insert(Problem { code, title });
        response
    }
}
