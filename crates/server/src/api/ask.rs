use std::convert::Infallible;

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection, rejection::PathRejection},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
};
use futures_util::{Stream, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::{AppState, auth::CurrentUser, documents::id};
use crate::{
    db::{Conversation, Trace},
    error::AppError,
    services::ask,
};

#[derive(Deserialize)]
pub struct Ask {
    question: String,
    conversation_id: Option<Uuid>,
}

type Id = Result<Path<Uuid>, PathRejection>;

pub async fn ask(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    body: Result<Json<Ask>, JsonRejection>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, AppError> {
    let Json(body) = body.map_err(|_| AppError::Invalid("Send a JSON object with a question."))?;
    let permit = state
        .answering
        .clone()
        .try_acquire_owned()
        .map_err(|_| AppError::Busy)?;
    let question = ask::begin(&state.db, session, body.conversation_id, &body.question).await?;
    let (sender, receiver) = mpsc::channel(32);
    // A task of its own, so that a disconnect still saves what was written so far.
    tokio::spawn(ask::run(state.db, state.models, question, sender, permit));
    let events = stream::unfold(receiver, |mut receiver| async move {
        let event = receiver.recv().await?;
        // Events are plain structs, so this cannot fail; an empty comment is harmless.
        let event = Event::default()
            .json_data(event)
            .unwrap_or_else(|_| Event::default().comment(""));
        Some((Ok(event), receiver))
    });
    Ok(Sse::new(events).keep_alive(KeepAlive::default()))
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
) -> Result<Json<Vec<Conversation>>, AppError> {
    let mut tx = state.db.tenant(&session.tenant).await?;
    Ok(Json(tx.conversations(session.user_id).await?))
}

pub async fn one(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    path: Id,
) -> Result<Json<Value>, AppError> {
    let id = id(path)?;
    let mut tx = state.db.tenant(&session.tenant).await?;
    tx.require_conversation(session.user_id, id).await?;
    Ok(Json(
        json!({ "id": id, "messages": tx.messages(id).await? }),
    ))
}

pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    path: Id,
) -> Result<StatusCode, AppError> {
    let mut tx = state.db.tenant(&session.tenant).await?;
    tx.delete_conversation(session.user_id, id(path)?).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// How an answer was made: searches, passages found, timings.
pub async fn trace(
    State(state): State<AppState>,
    CurrentUser(session): CurrentUser,
    path: Id,
) -> Result<Json<Vec<Trace>>, AppError> {
    let mut tx = state.db.tenant(&session.tenant).await?;
    Ok(Json(tx.traces(session.user_id, id(path)?).await?))
}
