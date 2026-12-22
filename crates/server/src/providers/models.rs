//! Client for any server that speaks the OpenAI API: Ollama, LM Studio, OpenAI.

use std::time::Duration;

use anyhow::{Result, anyhow};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::ModelConfig;

/// Fixed by the type of the `chunks.embedding` column.
pub const DIMENSIONS: usize = 768;
const BATCH: usize = 32;
const ATTEMPTS: u32 = 3;

pub struct Models {
    http: reqwest::Client,
    config: ModelConfig,
}

#[derive(Clone, Serialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".into(),
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".into(),
            content: content.into(),
        }
    }
}

/// A reply that is still being written. Dropping it cancels the generation.
pub struct ChatStream {
    response: reqwest::Response,
    buffer: Vec<u8>,
    finished: bool,
}

#[derive(Debug)]
pub enum ModelError {
    /// Timeouts, connection errors, 429 and 5xx, after retrying.
    Unavailable(anyhow::Error),
    /// The server understood and refused, or answered with something unusable.
    Rejected(anyhow::Error),
}

#[derive(Deserialize)]
struct Embeddings {
    data: Vec<Embedding>,
}

#[derive(Deserialize)]
struct Embedding {
    index: usize,
    embedding: Vec<f32>,
}

impl Models {
    pub fn new(config: ModelConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            // Between two reads, so a long answer is fine but a silent server is not.
            .read_timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self { http, config })
    }

    pub fn embedding_model(&self) -> &str {
        &self.config.embedding_model
    }

    pub fn chat_model(&self) -> &str {
        &self.config.chat_model
    }

    /// Whether the model server is on this machine or this network. When unsure, no.
    pub fn is_local(&self) -> bool {
        let Ok(url) = url::Url::parse(&self.config.url) else {
            return false;
        };
        match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unique_local(),
            // A name without a dot can only be a machine or container nearby.
            Some(url::Host::Domain(name)) => {
                !name.contains('.') || name == "host.docker.internal" || name.ends_with(".local")
            }
            None => false,
        }
    }

    pub async fn is_reachable(&self) -> bool {
        let mut request = self
            .http
            .get(format!("{}/models", self.config.url))
            .timeout(Duration::from_secs(3));
        if let Some(key) = &self.config.api_key {
            request = request.bearer_auth(key);
        }
        request
            .send()
            .await
            .is_ok_and(|reply| reply.status().is_success())
    }

    pub fn context_tokens(&self) -> usize {
        self.config.context_tokens
    }

    pub async fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, ModelError> {
        self.embed_with("search_document: ", texts).await
    }

    pub async fn embed_queries(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, ModelError> {
        self.embed_with("search_query: ", texts).await
    }

    async fn embed_with(
        &self,
        prefix: &str,
        texts: &[String],
    ) -> Result<Vec<Vec<f32>>, ModelError> {
        // nomic-embed-text was trained with these prefixes and is worse without them.
        let prefix = if self.config.embedding_model.contains("nomic") {
            prefix
        } else {
            ""
        };
        let mut vectors = Vec::with_capacity(texts.len());
        for batch in texts.chunks(BATCH) {
            let input: Vec<String> = batch.iter().map(|text| format!("{prefix}{text}")).collect();
            vectors.extend(self.embed(&input).await?);
        }
        Ok(vectors)
    }

    pub async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        max_tokens: usize,
    ) -> Result<ChatStream, ModelError> {
        let body = json!({
            "model": self.config.chat_model, "messages": messages, "temperature": 0,
            "max_tokens": max_tokens, "stream": true
        });
        Ok(ChatStream {
            response: self.post("chat/completions", &body).await?,
            buffer: Vec::new(),
            finished: false,
        })
    }

    /// Retries until the server accepts the request. A reply that breaks off later is
    /// not retried, because part of it may already be on the user's screen.
    async fn post(&self, path: &str, body: &Value) -> Result<reqwest::Response, ModelError> {
        let mut attempt = 1;
        loop {
            match self.post_once(path, body).await {
                Err(ModelError::Unavailable(_)) if attempt < ATTEMPTS => {
                    tokio::time::sleep(Duration::from_millis(500 << attempt)).await;
                    attempt += 1;
                }
                result => return result,
            }
        }
    }

    async fn post_once(&self, path: &str, body: &Value) -> Result<reqwest::Response, ModelError> {
        let mut request = self
            .http
            .post(format!("{}/{path}", self.config.url))
            .json(body);
        if let Some(key) = &self.config.api_key {
            request = request.bearer_auth(key);
        }
        let response = request.send().await.map_err(transport)?;
        let status = response.status();
        // The body is not logged: it can repeat the document's text.
        if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            return Err(ModelError::Unavailable(anyhow!(
                "the model server answered {status}"
            )));
        }
        if !status.is_success() {
            return Err(ModelError::Rejected(anyhow!(
                "the model server answered {status}"
            )));
        }
        Ok(response)
    }

    async fn embed(&self, input: &[String]) -> Result<Vec<Vec<f32>>, ModelError> {
        let body = json!({ "model": self.config.embedding_model, "input": input });
        let response = self.post("embeddings", &body).await?;
        let body = response.bytes().await.map_err(transport)?;
        let mut answer: Embeddings = serde_json::from_slice(&body).map_err(|_| malformed())?;
        answer.data.sort_by_key(|item| item.index);
        let usable = answer.data.len() == input.len()
            && answer.data.iter().enumerate().all(|(i, item)| {
                item.index == i
                    && item.embedding.len() == DIMENSIONS
                    && item.embedding.iter().all(|value| value.is_finite())
            });
        if !usable {
            return Err(ModelError::Rejected(anyhow!(
                "expected {} embeddings with {DIMENSIONS} dimensions",
                input.len()
            )));
        }
        Ok(answer.data.into_iter().map(|item| item.embedding).collect())
    }
}

fn transport(error: reqwest::Error) -> ModelError {
    ModelError::Unavailable(error.into())
}

fn malformed() -> ModelError {
    ModelError::Rejected(anyhow!("the model server's reply is malformed"))
}

impl ChatStream {
    /// The next piece of text, or None once the reply is complete. A reply that stops
    /// without saying so is an error, not a short answer.
    pub async fn next(&mut self) -> Result<Option<String>, ModelError> {
        loop {
            // Whole lines only, so a character cut by a network chunk stays intact.
            while let Some(end) = self.buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.buffer.drain(..=end).collect();
                let line = std::str::from_utf8(&line).map_err(|_| malformed())?;
                let Some(data) = line.trim().strip_prefix("data:") else {
                    continue;
                };
                if data.trim() == "[DONE]" {
                    self.finished = true;
                    return Ok(None);
                }
                let event: Value = serde_json::from_str(data).map_err(|_| malformed())?;
                if !event["error"].is_null() {
                    return Err(ModelError::Unavailable(anyhow!(
                        "the model server reported an error"
                    )));
                }
                let choice = &event["choices"][0];
                self.finished |= !choice["finish_reason"].is_null();
                if let Some(text) = choice["delta"]["content"].as_str()
                    && !text.is_empty()
                {
                    return Ok(Some(text.to_owned()));
                }
            }
            match self.response.chunk().await.map_err(transport)? {
                Some(bytes) => self.buffer.extend_from_slice(&bytes),
                None if self.finished => return Ok(None),
                None => {
                    return Err(ModelError::Unavailable(anyhow!(
                        "the reply ended too early"
                    )));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_models_are_never_called_local() {
        for (url, local) in [
            ("http://localhost:11434/v1", true),
            ("http://192.168.1.5:1234/v1", true),
            ("http://host.docker.internal:11434/v1", true),
            ("http://ollama:11434/v1", true),
            ("https://api.openai.com/v1", false),
            ("https://localhost.example.com/v1", false),
            ("http://8.8.8.8/v1", false),
        ] {
            let models = Models::new(ModelConfig {
                url: url.into(),
                api_key: None,
                embedding_model: String::new(),
                chat_model: String::new(),
                context_tokens: 0,
            })
            .unwrap();
            assert_eq!(models.is_local(), local, "{url}");
        }
    }
}
