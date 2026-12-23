//! Turns a stored file or a URL into searchable chunks.

mod chunk;
pub use chunk::estimate_tokens;
pub mod extract;
mod fetch;
pub mod worker;

/// Why a document cannot be ingested. The code is stored on the document and shown
/// to the user, so it must never contain details.
#[derive(Debug)]
pub enum Failure {
    /// Trying again would give the same result.
    Permanent(&'static str),
    /// Worth retrying. The code is what the user sees if every attempt fails.
    Transient(&'static str, anyhow::Error),
}

impl From<crate::error::AppError> for Failure {
    fn from(error: crate::error::AppError) -> Self {
        let error = match error {
            crate::error::AppError::Internal(error) => error,
            crate::error::AppError::DatabaseUnavailable(error) => error.into(),
            other => anyhow::anyhow!("{other:?}"),
        };
        Self::Transient("internal", error)
    }
}
