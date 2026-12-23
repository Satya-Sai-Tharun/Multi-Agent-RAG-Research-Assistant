mod ask;
mod auth;
mod documents;
#[cfg(test)]
mod tests;
pub mod web;

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderName, HeaderValue, Method, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, delete, get, post},
};
use serde_json::json;
use tokio::sync::Semaphore;
use tracing::Instrument;
use uuid::Uuid;

use crate::{
    db::{Db, SystemDb},
    error::{AppError, Problem},
    providers::{files::Files, models::Models},
};

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub system: SystemDb,
    pub files: Files,
    pub models: Arc<Models>,
    /// Limits how many answers are written at once.
    pub answering: Arc<Semaphore>,
    pub origin: Arc<str>,
}

pub fn router(state: AppState, web: Option<Router>) -> Router {
    let router = Router::new()
        .route("/api/setup", get(auth::setup_needed).post(auth::set_up))
        .route("/api/login", post(auth::log_in))
        .route("/api/logout", post(auth::log_out))
        .route("/api/me", get(auth::me))
        .route(
            "/api/documents",
            get(documents::list).post(documents::upload),
        )
        .route("/api/documents/url", post(documents::add_url))
        .route(
            "/api/documents/{id}",
            delete(documents::remove).get(documents::one),
        )
        .route("/api/documents/{id}/retry", post(documents::retry))
        .route("/api/documents/{id}/file", get(documents::file))
        .route("/api/status", get(status))
        .route("/api/ask", post(ask::ask))
        .route("/api/conversations", get(ask::list))
        .route("/api/conversations/{id}", get(ask::one).delete(ask::remove))
        .route("/api/messages/{id}/trace", get(ask::trace))
        .route("/health/live", get(|| async { "ok" }))
        .route("/health/ready", get(ready))
        .route("/api/{*path}", any(|| async { AppError::NotFound }));
    match web {
        Some(web) => router.fallback_service(web),
        None => router.fallback(|| async { AppError::NotFound }),
    }
    .layer(middleware::from_fn_with_state(state.clone(), check_origin))
    .layer(middleware::from_fn(request_context))
    .with_state(state)
}

/// Which model answers, whether it can be reached, and whether questions and excerpts
/// leave this network to get there.
async fn status(State(state): State<AppState>, _: auth::CurrentUser) -> Json<serde_json::Value> {
    Json(json!({
        "model": state.models.chat_model(),
        "local": state.models.is_local(),
        "reachable": state.models.is_reachable().await,
    }))
}

async fn ready(State(state): State<AppState>) -> Result<&'static str, AppError> {
    tokio::try_join!(state.db.ping(), state.system.ping())?;
    Ok("ok")
}

/// Together with SameSite cookies, this stops other sites from acting for the user.
/// Browsers always send Origin on these methods, so a missing one is refused too.
async fn check_origin(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response, AppError> {
    let safe = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    let origin = request.headers().get(header::ORIGIN);
    if safe || origin.is_some_and(|origin| origin.as_bytes() == state.origin.as_bytes()) {
        Ok(next.run(request).await)
    } else {
        Err(AppError::WrongOrigin)
    }
}

/// Gives each request an ID, logs its outcome and writes the body of error responses.
async fn request_context(request: Request, next: Next) -> Response {
    let id = Uuid::new_v4().to_string();
    let span =
        tracing::info_span!("request", id, method = %request.method(), path = request.uri().path());
    async move {
        let started = std::time::Instant::now();
        let mut response = next.run(request).await;
        let status = response.status();
        if let Some(Problem { code, title }) = response.extensions_mut().remove() {
            let body = json!({ "code": code, "title": title, "status": status.as_u16(), "request_id": id });
            let content_type = [(header::CONTENT_TYPE, "application/problem+json")];
            response = (status, content_type, body.to_string()).into_response();
        }
        if let Ok(value) = HeaderValue::from_str(&id) {
            response
                .headers_mut()
                .insert(HeaderName::from_static("x-request-id"), value);
        }
        let duration_ms = started.elapsed().as_millis() as u64;
        tracing::info!(status = status.as_u16(), duration_ms, "done");
        response
    }
    .instrument(span)
    .await
}
