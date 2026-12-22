//! Answers one question: search, write, save.

use std::{sync::Arc, time::Instant};

use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, mpsc::Sender};
use uuid::Uuid;

use crate::{
    db::{Citation, Db, NewAnswer, Passage, Session, Trace},
    error::AppError,
    pipeline::{
        search,
        synthesize::{self, Answer},
    },
    providers::models::{ModelError, Models},
};

/// Earlier questions given to the model, to resolve words like "it".
const HISTORY: usize = 3;

/// Every stream ends with exactly one Done or Error, unless the client leaves first.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    Started {
        conversation_id: Uuid,
    },
    Stage {
        name: &'static str,
    },
    Token {
        text: String,
    },
    Citations {
        items: Vec<Citation>,
    },
    Done {
        message_id: Uuid,
        verdict: &'static str,
    },
    Error {
        code: &'static str,
        message: &'static str,
    },
}

pub struct Question {
    pub session: Session,
    pub conversation_id: Uuid,
    pub text: String,
    /// The user's own earlier questions, oldest first.
    earlier: Vec<String>,
}

enum Stop {
    /// The client closed the connection.
    Left,
    Failed(AppError),
}

impl From<AppError> for Stop {
    fn from(error: AppError) -> Self {
        Self::Failed(error)
    }
}

impl From<ModelError> for AppError {
    fn from(error: ModelError) -> Self {
        Self::ModelUnavailable(match error {
            ModelError::Unavailable(error) | ModelError::Rejected(error) => error,
        })
    }
}

/// Saves the question, in a new conversation if none is given.
pub async fn begin(
    db: &Db,
    session: Session,
    conversation_id: Option<Uuid>,
    text: &str,
) -> Result<Question, AppError> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 4000 {
        return Err(AppError::Invalid(
            "Enter a question of at most 4000 characters.",
        ));
    }
    let mut tx = db.tenant(&session.tenant).await?;
    let (conversation_id, history) = match conversation_id {
        Some(id) => {
            tx.require_conversation(session.user_id, id).await?;
            (id, tx.messages(id).await?)
        }
        None => {
            let title: String = text.chars().take(80).collect();
            let id = tx
                .create_conversation(&session.tenant, session.user_id, &title)
                .await?;
            (id, Vec::new())
        }
    };
    tx.add_question(&session.tenant, conversation_id, text)
        .await?;
    tx.commit().await?;
    let mut earlier: Vec<String> = history
        .into_iter()
        .filter(|message| message.role == "user")
        .map(|message| message.content)
        .collect();
    earlier.drain(..earlier.len().saturating_sub(HISTORY));
    Ok(Question {
        session,
        conversation_id,
        text: text.to_owned(),
        earlier,
    })
}

/// Runs until the answer is saved, even if the client leaves. The permit limits how
/// many run at once.
pub async fn run(
    db: Db,
    models: Arc<Models>,
    question: Question,
    events: Sender<StreamEvent>,
    _permit: OwnedSemaphorePermit,
) {
    let message_id = Uuid::new_v4();
    let mut work = Work {
        db: &db,
        models: &models,
        question: &question,
        events: &events,
        traces: Vec::new(),
        passages: Vec::new(),
        answer: Answer::new(0),
    };
    let started = StreamEvent::Started {
        conversation_id: question.conversation_id,
    };
    let result = match work.send(started).await {
        Ok(()) => work.answer().await,
        Err(stop) => Err(stop),
    };
    let Work {
        mut traces,
        passages,
        answer,
        ..
    } = work;

    let (status, verdict) = match &result {
        Ok(()) if answer.not_found() => ("complete", Some("not_found")),
        Ok(()) if answer.cited.is_empty() => ("complete", Some("uncited")),
        Ok(()) => ("complete", Some("cited")),
        Err(Stop::Left) => ("cancelled", None),
        Err(Stop::Failed(_)) => ("failed", None),
    };
    let content = if verdict == Some("not_found") {
        synthesize::NOT_FOUND_ANSWER.to_owned()
    } else {
        answer.text
    };
    let citations = answer
        .cited
        .iter()
        .filter(|_| status != "failed")
        .filter_map(|&number| {
            let passage = passages.get(number - 1)?;
            Some(Citation {
                marker: i32::try_from(number).ok()?,
                chunk_id: passage.chunk_id,
                document_id: passage.document_id,
                document_name: passage.document_name.clone(),
                page: passage.page,
                quote: passage.text.clone(),
            })
        })
        .collect();
    if let Err(Stop::Failed(error)) = &result {
        traces.push(trace(
            "error",
            Instant::now(),
            json!({ "code": error.code() }),
        ));
    }
    let saved = save(
        &db,
        &question,
        NewAnswer {
            id: message_id,
            conversation_id: question.conversation_id,
            content: content.clone(),
            status,
            verdict,
            citations,
            traces,
        },
    )
    .await;

    let mut last = Vec::new();
    match (result, saved) {
        (Err(Stop::Failed(error)), _) | (Ok(()), Err(error)) => {
            error.log();
            last.push(StreamEvent::Error {
                code: error.code(),
                message: error.title(),
            });
        }
        (Ok(()), Ok(items)) => {
            if verdict == Some("not_found") {
                last.push(StreamEvent::Token { text: content });
            }
            last.push(StreamEvent::Citations { items });
            last.push(StreamEvent::Done {
                message_id,
                verdict: verdict.unwrap_or("uncited"),
            });
        }
        (Err(Stop::Left), Ok(_)) => {}
        (Err(Stop::Left), Err(error)) => error.log(),
    }
    for event in last {
        if events.send(event).await.is_err() {
            return; // The client left; the answer is saved.
        }
    }
}

async fn save(db: &Db, question: &Question, answer: NewAnswer) -> Result<Vec<Citation>, AppError> {
    let mut tx = db.tenant(&question.session.tenant).await?;
    let citations = tx.add_answer(&question.session.tenant, answer).await?;
    tx.commit().await?;
    Ok(citations)
}

fn trace(stage: &str, started: Instant, detail: Value) -> Trace {
    Trace {
        stage: stage.to_owned(),
        duration_ms: i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX),
        detail,
    }
}

struct Work<'a> {
    db: &'a Db,
    models: &'a Models,
    question: &'a Question,
    events: &'a Sender<StreamEvent>,
    traces: Vec<Trace>,
    passages: Vec<Passage>,
    answer: Answer,
}

impl Work<'_> {
    async fn send(&self, event: StreamEvent) -> Result<(), Stop> {
        self.events.send(event).await.map_err(|_| Stop::Left)
    }

    /// Drops the work, and with it the request to the model, once the client leaves.
    async fn unless_left<T>(&self, work: impl Future<Output = T>) -> Result<T, Stop> {
        tokio::select! {
            result = work => Ok(result),
            () = self.events.closed() => Err(Stop::Left),
        }
    }

    async fn answer(&mut self) -> Result<(), Stop> {
        self.send(StreamEvent::Stage { name: "searching" }).await?;
        let (passages, search_trace) = self.unless_left(self.search()).await??;
        self.traces.push(search_trace);
        self.answer = Answer::new(passages.len());
        self.passages = passages;
        if self.passages.is_empty() {
            return Ok(()); // Nothing to answer from, so the model is not asked.
        }

        self.send(StreamEvent::Stage { name: "answering" }).await?;
        self.write().await
    }

    async fn search(&self) -> Result<(Vec<Passage>, Trace), AppError> {
        let started = Instant::now();
        let question = &self.question.text;
        let searches = search::queries(self.question.earlier.last(), question);
        let vectors = self.models.embed_queries(&searches).await?;
        let mut tx = self.db.tenant(&self.question.session.tenant).await?;
        let mut lists = Vec::new();
        for (search, vector) in searches.iter().zip(&vectors) {
            lists.push(
                tx.search_dense(vector, self.models.embedding_model())
                    .await?,
            );
            lists.push(tx.search_sparse(search).await?);
        }
        tx.commit().await?;
        let ranked = search::fuse(lists);
        let found: Vec<Value> = ranked
            .iter()
            .take(20)
            .map(|r| {
                json!({
                    "chunk_id": r.passage.chunk_id, "document_id": r.passage.document_id,
                    "document": r.passage.document_name, "page": r.passage.page, "score": r.score,
                })
            })
            .collect();
        let candidates = ranked.len();
        let ranked = ranked.into_iter().map(|r| r.passage).collect();
        let passages = synthesize::select(ranked, question, self.models.context_tokens());
        if passages.is_empty() && candidates > 0 {
            return Err(AppError::Internal(anyhow::anyhow!(
                "RAG_CONTEXT_TOKENS is too small for even one passage"
            )));
        }
        let detail = json!({ "searches": searches.len(), "used": passages.len(), "candidates": candidates, "found": found });
        Ok((passages, trace("search", started, detail)))
    }

    async fn write(&mut self) -> Result<(), Stop> {
        let started = Instant::now();
        let messages =
            synthesize::messages(&self.passages, &self.question.earlier, &self.question.text);
        let request = self
            .models
            .chat_stream(&messages, synthesize::MAX_ANSWER_TOKENS);
        let mut reply = self.unless_left(request).await?.map_err(AppError::from)?;
        let mut first_token_ms = None;
        let result = loop {
            let token = match self.unless_left(reply.next()).await {
                Ok(Ok(Some(token))) => token,
                Ok(Ok(None)) => break Ok(()),
                Ok(Err(error)) => break Err(AppError::from(error).into()),
                Err(stop) => break Err(stop),
            };
            first_token_ms.get_or_insert_with(|| started.elapsed().as_millis() as u64);
            let text = self.answer.push(&token);
            if !text.is_empty()
                && let Err(stop) = self.send(StreamEvent::Token { text }).await
            {
                break Err(stop);
            }
        };
        let text = self.answer.finish();
        let detail = json!({
            "prompt": synthesize::PROMPT_VERSION, "model": self.models.chat_model(),
            "first_token_ms": first_token_ms, "cited": self.answer.cited,
        });
        self.traces.push(trace("answer", started, detail));
        result?;
        if !self.answer.not_found() && self.answer.is_blank() {
            return Err(AppError::UnusableAnswer.into());
        }
        if !text.is_empty() {
            self.send(StreamEvent::Token { text }).await?;
        }
        Ok(())
    }
}
