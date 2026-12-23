use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use super::{TenantContext, TenantTx};
use crate::error::AppError;

/// A chunk found by a search, with what is needed to cite it.
pub struct Passage {
    pub chunk_id: Uuid,
    pub document_id: Uuid,
    pub document_name: String,
    pub page: Option<i32>,
    pub heading: Option<String>,
    pub text: String,
}

#[derive(Serialize)]
pub struct Conversation {
    pub id: Uuid,
    pub title: String,
}

#[derive(Serialize)]
pub struct Message {
    pub id: Uuid,
    pub role: String,
    pub content: String,
    pub status: String,
    pub verdict: Option<String>,
    pub citations: Vec<Citation>,
}

#[derive(Serialize, Clone)]
pub struct Citation {
    /// The number in the answer, as in [2].
    pub marker: i32,
    pub chunk_id: Uuid,
    pub document_id: Uuid,
    pub document_name: String,
    pub page: Option<i32>,
    pub quote: String,
}

#[derive(Serialize)]
pub struct Trace {
    pub stage: String,
    pub duration_ms: i32,
    /// IDs, scores and counts. Never document text.
    pub detail: Value,
}

pub struct NewAnswer {
    pub id: Uuid,
    pub conversation_id: Uuid,
    pub content: String,
    pub status: &'static str,
    pub verdict: Option<&'static str>,
    pub citations: Vec<Citation>,
    pub traces: Vec<Trace>,
}

const SEARCH_LIMIT: i64 = 20;

impl TenantTx {
    /// Exact nearest neighbours. Compares only vectors made by the same model.
    pub async fn search_dense(
        &mut self,
        embedding: &[f32],
        model: &str,
    ) -> Result<Vec<Passage>, AppError> {
        Ok(sqlx::query_as!(
            Passage,
            "SELECT c.id AS chunk_id, c.document_id, d.name AS document_name, c.page, c.heading, c.text
             FROM chunks c JOIN documents d ON d.id = c.document_id
             WHERE c.embedding_model = $2
             ORDER BY c.embedding <=> $1::text::vector, c.id LIMIT $3",
            serde_json::json!(embedding).to_string(),
            model,
            SEARCH_LIMIT
        )
        .fetch_all(&mut *self.tx)
        .await?)
    }

    /// Full text, matching any word. Requiring all of them finds nothing for a long question.
    pub async fn search_sparse(&mut self, words: &str) -> Result<Vec<Passage>, AppError> {
        Ok(sqlx::query_as!(
            Passage,
            "WITH q AS (SELECT replace(plainto_tsquery('english', $1)::text, '&', '|')::tsquery AS q)
             SELECT c.id AS chunk_id, c.document_id, d.name AS document_name, c.page, c.heading, c.text
             FROM q, chunks c JOIN documents d ON d.id = c.document_id
             WHERE c.tsv @@ q.q
             ORDER BY ts_rank(c.tsv, q.q, 1) DESC, c.id LIMIT $2",
            words,
            SEARCH_LIMIT
        )
        .fetch_all(&mut *self.tx)
        .await?)
    }

    pub async fn create_conversation(
        &mut self,
        context: &TenantContext,
        user_id: Uuid,
        title: &str,
    ) -> Result<Uuid, AppError> {
        Ok(sqlx::query_scalar!(
            "INSERT INTO conversations (tenant_id, user_id, title) VALUES ($1, $2, $3) RETURNING id",
            context.id(),
            user_id,
            title
        )
        .fetch_one(&mut *self.tx)
        .await?)
    }

    pub async fn conversations(&mut self, user_id: Uuid) -> Result<Vec<Conversation>, AppError> {
        // ponytail: no paging; add it when someone has more than 200 conversations.
        Ok(sqlx::query_as!(
            Conversation,
            "SELECT id, title FROM conversations WHERE user_id = $1
             ORDER BY created_at DESC, id LIMIT 200",
            user_id
        )
        .fetch_all(&mut *self.tx)
        .await?)
    }

    /// Conversations are private to their user, also within a tenant.
    pub async fn require_conversation(&mut self, user_id: Uuid, id: Uuid) -> Result<(), AppError> {
        sqlx::query!(
            "SELECT id FROM conversations WHERE id = $1 AND user_id = $2",
            id,
            user_id
        )
        .fetch_optional(&mut *self.tx)
        .await?
        .map(|_| ())
        .ok_or(AppError::NotFound)
    }

    pub async fn delete_conversation(&mut self, user_id: Uuid, id: Uuid) -> Result<(), AppError> {
        let deleted = sqlx::query!(
            "DELETE FROM conversations WHERE id = $1 AND user_id = $2",
            id,
            user_id
        )
        .execute(&mut *self.tx)
        .await?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    /// Oldest first.
    pub async fn messages(&mut self, conversation_id: Uuid) -> Result<Vec<Message>, AppError> {
        let mut messages: Vec<Message> = sqlx::query!(
            "SELECT id, role, content, status, verdict FROM messages
             WHERE conversation_id = $1 ORDER BY position",
            conversation_id
        )
        .fetch_all(&mut *self.tx)
        .await?
        .into_iter()
        .map(|row| Message {
            id: row.id,
            role: row.role,
            content: row.content,
            status: row.status,
            verdict: row.verdict,
            citations: Vec::new(),
        })
        .collect();
        let citations = sqlx::query!(
            "SELECT c.* FROM citations c JOIN messages m ON m.id = c.message_id
             WHERE m.conversation_id = $1 ORDER BY c.marker",
            conversation_id
        )
        .fetch_all(&mut *self.tx)
        .await?;
        for row in citations {
            if let Some(message) = messages.iter_mut().find(|m| m.id == row.message_id) {
                message.citations.push(Citation {
                    marker: row.marker,
                    chunk_id: row.chunk_id,
                    document_id: row.document_id,
                    document_name: row.document_name,
                    page: row.page,
                    quote: row.quote,
                });
            }
        }
        Ok(messages)
    }

    pub async fn add_question(
        &mut self,
        context: &TenantContext,
        conversation_id: Uuid,
        question: &str,
    ) -> Result<(), AppError> {
        sqlx::query!(
            "INSERT INTO messages (tenant_id, conversation_id, role, content, status)
             VALUES ($1, $2, 'user', $3, 'complete')",
            context.id(),
            conversation_id,
            question
        )
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    /// Returns the citations that were kept. One is dropped if its document was deleted
    /// while the answer was being written.
    pub async fn add_answer(
        &mut self,
        context: &TenantContext,
        answer: NewAnswer,
    ) -> Result<Vec<Citation>, AppError> {
        sqlx::query!(
            "INSERT INTO messages (id, tenant_id, conversation_id, role, content, status, verdict)
             VALUES ($1, $2, $3, 'assistant', $4, $5, $6)",
            answer.id,
            context.id(),
            answer.conversation_id,
            answer.content,
            answer.status,
            answer.verdict
        )
        .execute(&mut *self.tx)
        .await?;
        let mut kept = Vec::new();
        for citation in answer.citations {
            let added = sqlx::query!(
                "INSERT INTO citations (tenant_id, message_id, marker, chunk_id, document_id,
                                        document_name, page, quote)
                 SELECT $1, $2, $3, $4, id, $6, $7, $8 FROM documents WHERE id = $5 FOR KEY SHARE",
                context.id(),
                answer.id,
                citation.marker,
                citation.chunk_id,
                citation.document_id,
                citation.document_name,
                citation.page,
                citation.quote
            )
            .execute(&mut *self.tx)
            .await?;
            if added.rows_affected() == 1 {
                kept.push(citation);
            }
        }
        for trace in answer.traces {
            sqlx::query!(
                "INSERT INTO query_traces (tenant_id, message_id, stage, duration_ms, detail)
                 VALUES ($1, $2, $3, $4, $5)",
                context.id(),
                answer.id,
                trace.stage,
                trace.duration_ms,
                trace.detail
            )
            .execute(&mut *self.tx)
            .await?;
        }
        Ok(kept)
    }

    pub async fn traces(
        &mut self,
        user_id: Uuid,
        message_id: Uuid,
    ) -> Result<Vec<Trace>, AppError> {
        let traces = sqlx::query_as!(
            Trace,
            "SELECT t.stage, t.duration_ms, t.detail
             FROM query_traces t
             JOIN messages m ON m.id = t.message_id
             JOIN conversations c ON c.id = m.conversation_id
             WHERE t.message_id = $1 AND c.user_id = $2 ORDER BY t.id",
            message_id,
            user_id
        )
        .fetch_all(&mut *self.tx)
        .await?;
        if traces.is_empty() {
            return Err(AppError::NotFound);
        }
        Ok(traces)
    }
}
