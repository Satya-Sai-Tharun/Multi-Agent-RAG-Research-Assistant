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
    Busy,
    UnusableAnswer,
    ModelUnavailable(anyhow::Error),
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

impl AppError {
    fn describe(&self) -> (StatusCode, &'static str, &'static str) {
        match self {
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
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found", "Not found."),
            Self::SetupDone => (
                StatusCode::CONFLICT,
                "setup_done",
                "The owner account already exists.",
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
            Self::Busy => (
                StatusCode::TOO_MANY_REQUESTS,
                "busy",
                "Too many questions are being answered. Try again shortly.",
            ),
            Self::UnusableAnswer => (
                StatusCode::BAD_GATEWAY,
                "unusable_answer",
                "The language model gave no usable answer. Try asking in another way.",
            ),
            Self::ModelUnavailable(_) => (
                StatusCode::BAD_GATEWAY,
                "model_unavailable",
                "The language model is not reachable. Your documents are safe; try again shortly.",
            ),
            Self::DatabaseUnavailable(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "database_unavailable",
                "The database is not reachable. Try again shortly.",
            ),
            Self::Internal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "Something went wrong on the server.",
            ),
        }
    }

    pub fn code(&self) -> &'static str {
        self.describe().1
    }

    pub fn title(&self) -> &'static str {
        self.describe().2
    }

    /// Logs failures of our own. Display, not Debug: a Postgres error's Debug output
    /// can include row values.
    pub fn log(&self) {
        let error = match self {
            Self::DatabaseUnavailable(error) => error.to_string(),
            Self::ModelUnavailable(error) | Self::Internal(error) => format!("{error:#}"),
            _ => return,
        };
        tracing::error!(error, code = self.code(), "request failed");
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        self.log();
        let (status, code, title) = self.describe();
        let mut response = status.into_response();
        response.extensions_mut().insert(Problem { code, title });
        response
    }
}
