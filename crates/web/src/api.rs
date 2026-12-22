//! Calls to the server and the stream of an answer.

use futures_util::StreamExt;
use gloo_net::http::Request;
use serde::{Deserialize, Serialize};
use web_sys::AbortSignal;

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Citation {
    pub marker: usize,
    pub document_id: String,
    pub document_name: String,
    pub page: Option<i32>,
    pub quote: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    Started { conversation_id: String },
    Stage { name: String },
    Token { text: String },
    Citations { items: Vec<Citation> },
    Done { verdict: String },
    Error { message: String },
}

#[derive(Serialize)]
struct Credentials<'a> {
    email: &'a str,
    password: &'a str,
}

#[derive(Serialize)]
struct Question<'a> {
    question: &'a str,
    conversation_id: Option<&'a str>,
}

#[derive(Deserialize)]
struct Problem {
    title: String,
}

const UNREACHABLE: &str = "The server cannot be reached. Try again shortly.";

async fn post(
    path: &str,
    body: &impl Serialize,
    signal: Option<&AbortSignal>,
) -> Result<gloo_net::http::Response, String> {
    let response = Request::post(path)
        .abort_signal(signal)
        .json(body)
        .map_err(|error| error.to_string())?
        .send()
        .await
        .map_err(|_| UNREACHABLE.to_owned())?;
    if response.ok() {
        return Ok(response);
    }
    Err(response
        .json::<Problem>()
        .await
        .map_or_else(|_| UNREACHABLE.to_owned(), |problem| problem.title))
}

pub async fn signed_in() -> bool {
    matches!(Request::get("/api/me").send().await, Ok(response) if response.ok())
}

pub async fn log_in(email: &str, password: &str) -> Result<(), String> {
    post("/api/login", &Credentials { email, password }, None).await?;
    Ok(())
}

/// Reports each event. An answer that breaks off is an error, never a finished answer.
pub async fn ask(
    question: &str,
    conversation_id: Option<&str>,
    signal: &AbortSignal,
    mut on_event: impl FnMut(StreamEvent),
) -> Result<(), String> {
    let lost = || "The connection was lost before the answer was complete.".to_owned();
    let question = Question {
        question,
        conversation_id,
    };
    let response = post("/api/ask", &question, Some(signal)).await?;
    let body = response.body().ok_or_else(lost)?;
    let mut chunks = wasm_streams::ReadableStream::from_raw(body).into_stream();
    // Bytes, not text: a chunk can end in the middle of a character, a line cannot.
    let mut buffer: Vec<u8> = Vec::new();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|_| lost())?;
        buffer.extend(leptos::web_sys::js_sys::Uint8Array::new(&chunk).to_vec());
        while let Some(end) = buffer.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let Some(data) = line.strip_prefix(b"data:") else {
                continue;
            };
            match serde_json::from_slice(data).map_err(|error| error.to_string())? {
                StreamEvent::Error { message } => return Err(message),
                event => {
                    let done = matches!(event, StreamEvent::Done { .. });
                    on_event(event);
                    if done {
                        return Ok(());
                    }
                }
            }
        }
    }
    Err(lost())
}
