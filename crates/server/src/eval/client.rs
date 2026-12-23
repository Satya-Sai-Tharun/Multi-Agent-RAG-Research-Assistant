//! The server's HTTP API, as a browser would use it.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};

use super::{Page, Question};

pub struct Client {
    http: reqwest::Client,
    api: String,
    cookie: String,
}

#[derive(Debug, Default)]
pub struct Reply {
    pub answer: String,
    pub retrieved: Vec<Page>,
    pub first_token: Option<Duration>,
    pub total: Duration,
}

impl Client {
    /// Creates the owner account on a new server, or signs in to one that an earlier
    /// evaluation set up. The account is fixed because the server is a throwaway.
    pub async fn connect(api: String) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(300))
            .build()?;
        let account = json!({ "email": "eval@localhost", "password": "evaluation only" });
        let enter = async |path: &str| {
            http.post(format!("{api}/api/{path}"))
                .header(header::ORIGIN, &api)
                .json(&account)
                .send()
                .await
                .with_context(|| format!("is the server running at {api}?"))
        };
        let mut response = enter("setup").await?;
        if response.status() == StatusCode::CONFLICT {
            response = enter("login").await?;
        }
        ensure!(
            response.status().is_success(),
            "cannot sign in ({}). Use a server with a new database, and check that \
             RAG_PUBLIC_URL is {api}",
            response.status()
        );
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .context("the server sent no session cookie")?
            .to_owned();
        Ok(Self { http, api, cookie })
    }

    pub async fn document_count(&self) -> Result<usize> {
        let documents = self.get("documents").await?;
        Ok(documents.as_array().context("not a list")?.len())
    }

    pub async fn upload(&self, name: &str, pdf: Vec<u8>) -> Result<String> {
        let body: Value = self
            .request(reqwest::Method::POST, &format!("documents?name={name}.pdf"))
            .body(pdf)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(body["id"].as_str().context("no document id")?.to_owned())
    }

    pub async fn wait_ready(&self, id: &str, limit: Duration) -> Result<()> {
        let started = Instant::now();
        while started.elapsed() < limit {
            let document = self.get(&format!("documents/{id}")).await?;
            match document["status"].as_str() {
                Some("ready") => return Ok(()),
                Some("failed") => bail!("ingestion of {id} failed: {}", document["error_code"]),
                _ => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
        bail!("ingestion of {id} did not finish in {limit:?}; is a worker running?")
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        self.request(reqwest::Method::DELETE, &format!("documents/{id}"))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Earlier user turns are really asked first, so a follow-up is judged on the
    /// conversation the server itself produced. Only the last question is timed.
    pub async fn ask(&self, q: &Question) -> Result<Reply> {
        let mut conversation = Value::Null;
        for turn in q.history.iter().filter(|turn| turn.role == "user") {
            self.stream(&turn.content, &mut conversation).await?;
        }
        let (mut reply, message_id) = self.stream(&q.question, &mut conversation).await?;
        let trace = self.get(&format!("messages/{message_id}/trace")).await?;
        reply.retrieved = trace
            .as_array()
            .into_iter()
            .flatten()
            .filter(|stage| stage["stage"] == "search")
            .flat_map(|stage| stage["detail"]["found"].as_array())
            .flatten()
            .filter_map(|found| {
                Some(Page {
                    doc: found["document"]
                        .as_str()?
                        .trim_end_matches(".pdf")
                        .to_owned(),
                    page: u32::try_from(found["page"].as_u64()?).ok()?,
                })
            })
            .collect();
        Ok(reply)
    }

    async fn stream(&self, question: &str, conversation: &mut Value) -> Result<(Reply, String)> {
        let started = Instant::now();
        let mut response = self
            .request(reqwest::Method::POST, "ask")
            .json(&json!({ "question": question, "conversation_id": conversation }))
            .send()
            .await?
            .error_for_status()?;
        let mut reply = Reply::default();
        let mut buffer = Vec::new();
        let mut message_id = None;
        while let Some(bytes) = response.chunk().await? {
            buffer.extend_from_slice(&bytes);
            // Split on whole lines, so a character cut by a network chunk stays intact.
            while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buffer.drain(..=end).collect();
                let line = std::str::from_utf8(&line)?.trim_end();
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let event: Value = serde_json::from_str(data).context("stream event")?;
                match event["type"].as_str() {
                    Some("started") => *conversation = event["conversation_id"].clone(),
                    Some("token") => {
                        reply.first_token.get_or_insert_with(|| started.elapsed());
                        reply
                            .answer
                            .push_str(event["text"].as_str().unwrap_or_default());
                    }
                    Some("done") => message_id = event["message_id"].as_str().map(str::to_owned),
                    Some("error") => bail!("the server reported {}", event["code"]),
                    _ => {}
                }
            }
        }
        reply.total = started.elapsed();
        Ok((
            reply,
            message_id.context("the stream ended without a done event")?,
        ))
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}/api/{path}", self.api))
            .header(header::ORIGIN, &self.api)
            .header(header::COOKIE, &self.cookie)
    }

    async fn get(&self, path: &str) -> Result<Value> {
        Ok(self
            .request(reqwest::Method::GET, path)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
}
