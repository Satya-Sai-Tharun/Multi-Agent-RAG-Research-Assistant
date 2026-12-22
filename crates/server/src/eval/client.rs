//! The prototype's HTTP API. Stage 3 changes this file, not the scoring.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};

use super::{Page, Question};

pub struct Client {
    http: reqwest::Client,
    api: String,
}

#[derive(Debug, Default)]
pub struct Reply {
    pub answer: String,
    pub retrieved: Vec<Page>,
    pub first_token: Option<Duration>,
    pub total: Duration,
}

impl Client {
    pub fn new(api: String) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(300))
            .build()?;
        Ok(Self { http, api })
    }

    pub async fn total_chunks(&self) -> Result<u64> {
        let body = self.get("health").await?;
        body["total_chunks"]
            .as_u64()
            .context("health has no total_chunks")
    }

    pub async fn upload(&self, name: &str, pdf: Vec<u8>) -> Result<String> {
        let file = Part::bytes(pdf)
            .file_name(format!("{name}.pdf"))
            .mime_str("application/pdf")?;
        let form = Form::new()
            .part("file", file)
            .text("doc_name", name.to_owned());
        let body: Value = self
            .http
            .post(format!("{}/upload", self.api))
            .multipart(form)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(body["doc_id"]
            .as_str()
            .context("upload returned no doc_id")?
            .to_owned())
    }

    pub async fn wait_ready(&self, id: &str, limit: Duration) -> Result<u64> {
        let started = Instant::now();
        while started.elapsed() < limit {
            let body = self.get(&format!("documents/{id}/status")).await?;
            match body["status"].as_str() {
                Some("ready") => return Ok(body["chunk_count"].as_u64().unwrap_or(0)),
                Some("failed") => bail!("ingestion of {id} failed"),
                _ => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
        bail!("ingestion of {id} did not finish in {limit:?}")
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        self.http
            .delete(format!("{}/documents/{id}", self.api))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    pub async fn ask(&self, q: &Question) -> Result<Reply> {
        let started = Instant::now();
        let mut response = self
            .http
            .post(format!("{}/query", self.api))
            .json(&json!({
                "query": q.question,
                "stream": true,
                "conversation_history": q.history,
            }))
            .send()
            .await?
            .error_for_status()?;

        let mut reply = Reply::default();
        let mut buffer = Vec::new();
        let mut done = false;
        while let Some(bytes) = response.chunk().await? {
            buffer.extend_from_slice(&bytes);
            // Split on whole lines, so a character cut by a network chunk stays intact.
            while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buffer.drain(..=end).collect();
                let line = std::str::from_utf8(&line)?.trim_end();
                if let Some(data) = line.strip_prefix("data:") {
                    let event: Value = serde_json::from_str(data).context("stream event")?;
                    done |= reply.apply(&event, started);
                }
            }
        }
        ensure!(done, "the stream ended without a done event");
        reply.total = started.elapsed();
        Ok(reply)
    }

    async fn get(&self, path: &str) -> Result<Value> {
        Ok(self
            .http
            .get(format!("{}/{path}", self.api))
            .send()
            .await
            .with_context(|| format!("is the server running at {}?", self.api))?
            .error_for_status()?
            .json()
            .await?)
    }
}

impl Reply {
    /// Returns true on the final event.
    fn apply(&mut self, event: &Value, started: Instant) -> bool {
        match event["type"].as_str() {
            Some("token") => {
                self.first_token.get_or_insert_with(|| started.elapsed());
                self.answer
                    .push_str(event["content"].as_str().unwrap_or_default());
            }
            Some("meta") => {
                self.retrieved = event["citations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| {
                        Some(Page {
                            doc: c["source"].as_str()?.to_owned(),
                            page: u32::try_from(c["page"].as_u64()?).ok()?,
                        })
                    })
                    .collect();
            }
            Some("done") => return true,
            _ => {}
        }
        false
    }
}
