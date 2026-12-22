use axum::{
    Json,
    extract::{FromRequestParts, State, rejection::JsonRejection},
    http::{StatusCode, header, request::Parts},
    response::{AppendHeaders, IntoResponse},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::AppState;
use crate::{db::Session, error::AppError, services::auth};

const COOKIE: &str = "rag_session";

#[derive(Deserialize)]
pub struct Login {
    email: String,
    password: String,
}

/// The signed-in user. Taking this as an argument is what makes a route private.
pub struct CurrentUser(pub Session);

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let token = token(parts).ok_or(AppError::Unauthenticated)?;
        Ok(Self(auth::session(&state.system, token).await?))
    }
}

pub struct Token(Option<String>);

impl FromRequestParts<AppState> for Token {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _: &AppState) -> Result<Self, AppError> {
        Ok(Self(token(parts).map(str::to_owned)))
    }
}

fn token(parts: &Parts) -> Option<&str> {
    parts
        .headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

pub async fn setup_needed(State(state): State<AppState>) -> Result<Json<Value>, AppError> {
    let needed = !state.system.is_set_up().await?;
    Ok(Json(json!({ "needed": needed })))
}

pub async fn set_up(
    State(state): State<AppState>,
    body: Result<Json<Login>, JsonRejection>,
) -> Result<impl IntoResponse, AppError> {
    let login = parse(body)?;
    let token = auth::set_up(&state.system, &login.email, login.password).await?;
    Ok((StatusCode::CREATED, set_cookie(&token, 30 * 24 * 60 * 60)))
}

pub async fn log_in(
    State(state): State<AppState>,
    body: Result<Json<Login>, JsonRejection>,
) -> Result<impl IntoResponse, AppError> {
    let login = parse(body)?;
    let token = auth::log_in(&state.system, &login.email, login.password).await?;
    Ok((
        StatusCode::NO_CONTENT,
        set_cookie(&token, 30 * 24 * 60 * 60),
    ))
}

pub async fn log_out(
    State(state): State<AppState>,
    Token(token): Token,
) -> Result<impl IntoResponse, AppError> {
    if let Some(token) = token {
        auth::log_out(&state.system, &token).await?;
    }
    Ok((StatusCode::NO_CONTENT, set_cookie("", 0)))
}

pub async fn me(CurrentUser(session): CurrentUser) -> Json<Value> {
    Json(json!({ "email": session.email, "role": session.role }))
}

fn parse(body: Result<Json<Login>, JsonRejection>) -> Result<Login, AppError> {
    // The rejection is dropped because its text can quote the request body.
    body.map(|Json(login)| login)
        .map_err(|_| AppError::Invalid("Send a JSON object with an email and a password."))
}

fn set_cookie(token: &str, max_age: u32) -> AppendHeaders<[(header::HeaderName, String); 1]> {
    let cookie =
        format!("{COOKIE}={token}; Max-Age={max_age}; Path=/; HttpOnly; Secure; SameSite=Lax");
    AppendHeaders([(header::SET_COOKIE, cookie)])
}
