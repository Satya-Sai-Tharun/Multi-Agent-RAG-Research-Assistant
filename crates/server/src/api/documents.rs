use axum::{
    Json,
    body::Body,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::IntoResponse,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{AppState, auth::CurrentUser};
use crate::{db::Document, error::AppError, services::documents};

#[derive(Deserialize)]
pub struct Upload {
    name: String,
}

#[derive(Deserialize)]
pub struct AddUrl {
    url: String,
}

type Id = Result<Path<Uuid>, PathRejection>;

/// Something that is not an ID names no document.
pub fn id(path: Id) -> Result<Uuid, AppError> {
    path.map(|Path(id)| id).map_err(|_| AppError::NotFound)
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
) -> Result<Json<Vec<Document>>, AppError> {
    let mut tx = state.db.tenant(&session.tenant).await?;
    Ok(Json(tx.documents().await?))
}

pub async fn one(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    path: Id,
) -> Result<Json<Document>, AppError> {
    let mut tx = state.db.tenant(&session.tenant).await?;
    Ok(Json(tx.document(id(path)?).await?))
}

/// The original PDF, so a citation can be opened at its page. Web pages are not served:
/// their scripts would run with this application's cookies.
pub async fn file(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    path: Id,
) -> Result<impl IntoResponse, AppError> {
    let bytes = documents::pdf(&state.db, &state.files, &session, id(path)?).await?;
    let headers = [
        (header::CONTENT_TYPE, "application/pdf"),
        (header::CONTENT_DISPOSITION, "inline"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "private, no-store"),
    ];
    Ok((headers, bytes))
}

/// The request body is the file itself; the name's extension tells its kind.
pub async fn upload(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    query: Result<Query<Upload>, QueryRejection>,
    body: Body,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let Query(Upload { name }) =
        query.map_err(|_| AppError::Invalid("Send the document's name as ?name=."))?;
    let id = documents::upload(&state.db, &state.files, &session, &name, body).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": id }))))
}

pub async fn add_url(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    body: Result<Json<AddUrl>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let Json(AddUrl { url }) =
        body.map_err(|_| AppError::Invalid("Send a JSON object with a url."))?;
    let id = documents::add_url(&state.db, &session, &url).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": id }))))
}

pub async fn retry(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    path: Id,
) -> Result<StatusCode, AppError> {
    documents::retry(&state.db, &session, id(path)?).await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    path: Id,
) -> Result<StatusCode, AppError> {
    documents::delete(&state.db, &state.files, &session, id(path)?).await?;
    Ok(StatusCode::NO_CONTENT)
}
