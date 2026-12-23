//! All calls to the server.

use futures_util::StreamExt;
use gloo_net::http::{Request, RequestBuilder, Response};
use leptos::prelude::window;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use wasm_bindgen::JsValue;
use web_sys::{AbortSignal, Event, File};

/// Sent to the window when the session has ended, so the page can ask to sign in.
pub const SIGNED_OUT: &str = "rag-signed-out";
const UNREACHABLE: &str = "The server cannot be reached. Try again shortly.";

#[derive(Clone, Debug, PartialEq)]
pub struct ApiError {
    pub message: String,
    pub status: u16,
}

impl ApiError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: 0,
        }
    }
}

type Result<T> = std::result::Result<T, ApiError>;

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Citation {
    /// The number in the answer, as in [2].
    pub marker: i32,
    pub document_id: String,
    pub document_name: String,
    pub page: Option<i32>,
    pub quote: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Document {
    pub id: String,
    pub name: String,
    pub status: DocumentStatus,
    pub page_count: Option<i32>,
    pub error_code: Option<String>,
    pub source_url: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DocumentStatus {
    Pending,
    Processing,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Cited,
    Uncited,
    NotFound,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    Complete,
    Cancelled,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
    pub status: MessageStatus,
    pub verdict: Option<Verdict>,
    pub citations: Vec<Citation>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Conversation {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Status {
    pub model: String,
    pub local: bool,
    pub reachable: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Searching,
    Answering,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    Started { conversation_id: String },
    Stage { name: Stage },
    Token { text: String },
    Citations { items: Vec<Citation> },
    Done { verdict: Verdict },
    Error { message: String },
}

#[derive(Serialize)]
struct Credentials<'a> {
    email: &'a str,
    password: &'a str,
}

async fn check(response: std::result::Result<Response, gloo_net::Error>) -> Result<Response> {
    #[derive(Deserialize)]
    struct Problem {
        title: String,
    }
    let response = response.map_err(|_| ApiError::new(UNREACHABLE))?;
    if response.ok() {
        return Ok(response);
    }
    let status = response.status();
    if status == 401
        && !response.url().ends_with("/login")
        && let Ok(event) = Event::new(SIGNED_OUT)
    {
        // Fails only if no listener may run, and then there is nobody to tell.
        let _ = window().dispatch_event(&event);
    }
    let message = match response.json::<Problem>().await {
        Ok(problem) => problem.title,
        Err(_) => UNREACHABLE.to_owned(),
    };
    Err(ApiError { message, status })
}

async fn send(request: RequestBuilder) -> Result<Response> {
    check(request.send().await).await
}

async fn send_json(request: RequestBuilder, body: &impl Serialize) -> Result<Response> {
    let request = request
        .json(body)
        .map_err(|error| ApiError::new(error.to_string()))?;
    check(request.send().await).await
}

async fn get<T: DeserializeOwned>(path: &str) -> Result<T> {
    send(Request::get(path)).await?.json().await.map_err(|_| {
        ApiError::new("The server sent an answer this page does not understand. Reload it.")
    })
}

pub async fn setup_needed() -> Result<bool> {
    #[derive(Deserialize)]
    struct Setup {
        needed: bool,
    }
    Ok(get::<Setup>("/api/setup").await?.needed)
}

pub async fn signed_in() -> Result<bool> {
    match send(Request::get("/api/me")).await {
        Ok(_) => Ok(true),
        Err(error) if error.status == 401 => Ok(false),
        Err(error) => Err(error),
    }
}

/// Signs in, or with `setup` creates the owner account on a new server.
pub async fn enter(setup: bool, email: &str, password: &str) -> Result<()> {
    let path = if setup { "/api/setup" } else { "/api/login" };
    send_json(Request::post(path), &Credentials { email, password }).await?;
    Ok(())
}

pub async fn log_out() -> Result<()> {
    send(Request::post("/api/logout")).await.map(drop)
}

pub async fn status() -> Result<Status> {
    get("/api/status").await
}

pub async fn documents() -> Result<Vec<Document>> {
    get("/api/documents").await
}

pub async fn upload(file: File) -> Result<()> {
    let name = String::from(js_sys::encode_uri_component(&file.name()));
    let request = Request::post(&format!("/api/documents?name={name}"))
        .body(JsValue::from(file))
        .map_err(|error| ApiError::new(error.to_string()))?;
    check(request.send().await).await.map(drop)
}

pub async fn add_url(url: &str) -> Result<()> {
    let body = serde_json::json!({ "url": url });
    send_json(Request::post("/api/documents/url"), &body)
        .await
        .map(drop)
}

pub async fn retry_document(id: &str) -> Result<()> {
    send(Request::post(&format!("/api/documents/{id}/retry")))
        .await
        .map(drop)
}

pub async fn delete_document(id: &str) -> Result<()> {
    send(Request::delete(&format!("/api/documents/{id}")))
        .await
        .map(drop)
}

pub async fn conversations() -> Result<Vec<Conversation>> {
    get("/api/conversations").await
}

pub async fn messages(conversation: &str) -> Result<Vec<Message>> {
    #[derive(Deserialize)]
    struct Saved {
        messages: Vec<Message>,
    }
    let path = format!(
        "/api/conversations/{}",
        js_sys::encode_uri_component(conversation)
    );
    Ok(get::<Saved>(&path).await?.messages)
}

pub async fn delete_conversation(id: &str) -> Result<()> {
    send(Request::delete(&format!("/api/conversations/{id}")))
        .await
        .map(drop)
}

/// Reports each event until the answer is complete. An answer that fails or breaks off is
/// an error, so a cut connection never looks like a finished answer.
pub async fn ask(
    question: &str,
    conversation: Option<&str>,
    signal: &AbortSignal,
    mut on_event: impl FnMut(StreamEvent),
) -> Result<Verdict> {
    let lost = || ApiError::new("The connection was lost before the answer was complete.");
    let body = serde_json::json!({ "question": question, "conversation_id": conversation });
    let request = Request::post("/api/ask").abort_signal(Some(signal));
    let response = send_json(request, &body).await?;
    let stream = response.body().ok_or_else(lost)?;
    let mut chunks = wasm_streams::ReadableStream::from_raw(stream).into_stream();
    // Bytes, not text: a chunk can end in the middle of a character, a line cannot.
    let mut buffer: Vec<u8> = Vec::new();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|_| lost())?;
        buffer.extend(js_sys::Uint8Array::new(&chunk).to_vec());
        while let Some(end) = buffer.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let Some(data) = line.strip_prefix(b"data:") else {
                continue;
            };
            match serde_json::from_slice(data).map_err(|_| lost())? {
                StreamEvent::Error { message } => return Err(ApiError::new(message)),
                StreamEvent::Done { verdict } => return Ok(verdict),
                event => on_event(event),
            }
        }
    }
    Err(lost())
}
