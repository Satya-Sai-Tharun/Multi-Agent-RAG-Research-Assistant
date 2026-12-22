//! Client for any server that speaks the OpenAI API: Ollama, LM Studio, OpenAI.

use std::time::Duration;

use anyhow::{Result, anyhow};
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::json;

use crate::config::ModelConfig;

/// Fixed by the type of the `chunks.embedding` column.
pub const DIMENSIONS: usize = 768;
const BATCH: usize = 32;
const ATTEMPTS: u32 = 3;

pub struct Models {
    http: reqwest::Client,
    config: ModelConfig,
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
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self { http, config })
    }

    pub fn embedding_model(&self) -> &str {
        &self.config.embedding_model
    }

    pub async fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, ModelError> {
        // nomic-embed-text was trained with these prefixes and is worse without them.
        let prefix = if self.config.embedding_model.contains("nomic") {
            "search_document: "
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

    async fn embed(&self, input: &[String]) -> Result<Vec<Vec<f32>>, ModelError> {
        let mut attempt = 1;
        loop {
            match self.embed_once(input).await {
                Err(ModelError::Unavailable(_)) if attempt < ATTEMPTS => {
                    tokio::time::sleep(Duration::from_millis(500 << attempt)).await;
                    attempt += 1;
                }
                result => return result,
            }
        }
    }

    async fn embed_once(&self, input: &[String]) -> Result<Vec<Vec<f32>>, ModelError> {
        let transport = |error: reqwest::Error| ModelError::Unavailable(error.into());
        let mut request = self
            .http
            .post(format!("{}/embeddings", self.config.url))
            .json(&json!({ "model": self.config.embedding_model, "input": input }));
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
        let body = response.bytes().await.map_err(transport)?;
        let mut answer: Embeddings = serde_json::from_slice(&body)
            .map_err(|_| ModelError::Rejected(anyhow!("the embedding response is malformed")))?;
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
