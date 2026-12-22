//! Owner setup, login, logout and session lookup.

use std::sync::LazyLock;

use anyhow::{Context, anyhow};
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::{
    db::{Session, SystemDb},
    error::AppError,
};

/// Each hash uses about 19 MiB and a CPU core, and anyone can ask for one by logging in.
static HASHING: Semaphore = Semaphore::const_new(4);

/// Checked when the email is unknown, so that both failures take equally long.
static DUMMY_HASH: LazyLock<Option<String>> = LazyLock::new(|| hash("unused password").ok());

pub async fn set_up(db: &SystemDb, email: &str, password: String) -> Result<String, AppError> {
    let email = normalize_email(email)?;
    if password.chars().count() < 12 || password.len() > 1024 {
        return Err(AppError::Invalid(
            "The password must have at least 12 characters and at most 1024 bytes.",
        ));
    }
    // Checked again under a lock in create_owner; this only avoids the hashing cost.
    if db.is_set_up().await? {
        return Err(AppError::SetupDone);
    }
    let password_hash = hashing(move || hash(&password)).await??;
    let user_id = db.create_owner(&email, &password_hash).await?;
    start_session(db, user_id).await
}

pub async fn log_in(db: &SystemDb, email: &str, password: String) -> Result<String, AppError> {
    let email = normalize_email(email)?;
    if password.len() > 1024 {
        return Err(AppError::WrongCredentials);
    }
    let found = db.credentials(&email).await?;
    let (user_id, stored) = match found {
        Some(user) => (Some(user.user_id), Some(user.password_hash)),
        None => (None, None),
    };
    let matches = hashing(move || {
        let stored = stored
            .as_deref()
            .or(DUMMY_HASH.as_deref())
            .context("no hash to compare with")?;
        match Argon2::default().verify_password(password.as_bytes(), stored) {
            Ok(()) => Ok(true),
            Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
            Err(error) => Err(anyhow!("stored password hash is unusable: {error}")),
        }
    })
    .await??;
    match user_id {
        Some(user_id) if matches => start_session(db, user_id).await,
        _ => Err(AppError::WrongCredentials),
    }
}

pub async fn log_out(db: &SystemDb, token: &str) -> Result<(), AppError> {
    db.delete_session(&token_hash(token)).await
}

pub async fn session(db: &SystemDb, token: &str) -> Result<Session, AppError> {
    db.session(&token_hash(token))
        .await?
        .ok_or(AppError::Unauthenticated)
}

async fn start_session(db: &SystemDb, user_id: uuid::Uuid) -> Result<String, AppError> {
    let token: String = rand::random::<[u8; 32]>()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if db.create_session(user_id, &token_hash(&token)).await? {
        Ok(token)
    } else {
        Err(AppError::WrongCredentials)
    }
}

/// A plain hash is enough: the token is 256 random bits, so it cannot be guessed.
fn token_hash(token: &str) -> [u8; 32] {
    Sha256::digest(token).into()
}

fn hash(password: &str) -> anyhow::Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|error| anyhow!("password hashing failed: {error}"))
}

async fn hashing<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> anyhow::Result<T> {
    let permit = HASHING.acquire().await?;
    tokio::task::spawn_blocking(move || {
        // Held here so that a disconnected client does not free the slot early.
        let _permit = permit;
        work()
    })
    .await
    .context("password hashing stopped")
}

fn normalize_email(email: &str) -> Result<String, AppError> {
    let email = email.trim().to_lowercase();
    let valid = email.len() <= 254
        && !email.contains(|c: char| c.is_whitespace() || c.is_control())
        && email
            .split_once('@')
            .is_some_and(|(name, host)| !name.is_empty() && !host.is_empty());
    if valid {
        Ok(email)
    } else {
        Err(AppError::Invalid("Enter a valid email address."))
    }
}
