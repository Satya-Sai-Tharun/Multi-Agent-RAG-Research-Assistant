use anyhow::Result;
use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction, postgres::PgConnectOptions};
use uuid::Uuid;

use super::TenantContext;
use crate::error::AppError;

#[derive(Clone)]
pub struct Db {
    pub(super) pool: PgPool,
}

/// The only way to reach tenant data. Never hold one across a model call.
pub struct TenantTx {
    pub(super) tx: Transaction<'static, Postgres>,
}

/// Where a document's content comes from.
pub struct Source {
    pub kind: String,
    pub url: Option<String>,
    pub name: String,
}

pub struct NewChunk {
    pub page: Option<i32>,
    pub heading: Option<String>,
    pub text: String,
    pub tokens: i32,
    pub embedding: Vec<f32>,
}

#[derive(Serialize)]
pub struct Document {
    pub id: Uuid,
    pub name: String,
    pub status: String,
    pub page_count: Option<i32>,
    pub error_code: Option<String>,
    pub source_url: Option<String>,
}

impl Db {
    pub async fn connect(options: PgConnectOptions) -> Result<Self> {
        let pool = super::connect(options).await?;
        Ok(Self { pool })
    }

    pub async fn ping(&self) -> Result<(), AppError> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    pub async fn tenant(&self, context: &TenantContext) -> Result<TenantTx, AppError> {
        let mut tx = self.pool.begin().await?;
        // `true` limits the setting to this transaction, so a pooled connection
        // cannot carry it into the next request.
        sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
            .bind(context.tenant_id.to_string())
            .execute(&mut *tx)
            .await?;
        Ok(TenantTx { tx })
    }
}

impl TenantTx {
    /// Newest first. Row-level security limits this to the current tenant.
    pub async fn documents(&mut self) -> Result<Vec<Document>, AppError> {
        // ponytail: no paging; add it when a tenant has more than 500 documents.
        Ok(sqlx::query_as!(
            Document,
            "SELECT id, name, status, page_count, error_code, source_url
             FROM documents ORDER BY created_at DESC, id LIMIT 500"
        )
        .fetch_all(&mut *self.tx)
        .await?)
    }

    pub async fn document(&mut self, id: Uuid) -> Result<Document, AppError> {
        sqlx::query_as!(
            Document,
            "SELECT id, name, status, page_count, error_code, source_url FROM documents WHERE id = $1",
            id
        )
        .fetch_optional(&mut *self.tx)
        .await?
        .ok_or(AppError::NotFound)
    }

    /// Adds the document and its job together, so neither can exist alone.
    pub async fn add_document(
        &mut self,
        context: &TenantContext,
        id: Uuid,
        source: &Source,
        content_hash: &[u8],
    ) -> Result<(), AppError> {
        let added = sqlx::query!(
            "INSERT INTO documents (id, tenant_id, name, source_kind, source_url, content_hash)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (tenant_id, content_hash) DO NOTHING",
            id,
            context.tenant_id,
            source.name,
            source.kind,
            source.url,
            content_hash
        )
        .execute(&mut *self.tx)
        .await?;
        if added.rows_affected() == 0 {
            return Err(AppError::Duplicate);
        }
        self.enqueue(context, id).await
    }

    pub async fn retry_document(
        &mut self,
        context: &TenantContext,
        id: Uuid,
    ) -> Result<(), AppError> {
        let updated = sqlx::query!(
            "UPDATE documents SET status = 'pending', error_code = NULL
             WHERE id = $1 AND status = 'failed'",
            id
        )
        .execute(&mut *self.tx)
        .await?;
        if updated.rows_affected() == 0 {
            // Tells a missing document apart from one that has not failed.
            self.document(id).await?;
            return Err(AppError::NotFailed);
        }
        self.enqueue(context, id).await
    }

    async fn enqueue(&mut self, context: &TenantContext, id: Uuid) -> Result<(), AppError> {
        sqlx::query!(
            "INSERT INTO jobs (document_id, tenant_id) VALUES ($1, $2)",
            id,
            context.tenant_id
        )
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    /// Chunks and any job go with it, through foreign keys.
    pub async fn delete_document(&mut self, id: Uuid) -> Result<(), AppError> {
        let deleted = sqlx::query!("DELETE FROM documents WHERE id = $1", id)
            .execute(&mut *self.tx)
            .await?;
        if deleted.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(())
    }

    /// Returns None if the document was deleted in the meantime.
    pub async fn start_ingestion(&mut self, id: Uuid) -> Result<Option<Source>, AppError> {
        Ok(sqlx::query_as!(
            Source,
            "UPDATE documents SET status = 'processing' WHERE id = $1
             RETURNING source_kind AS kind, source_url AS url, name",
            id
        )
        .fetch_optional(&mut *self.tx)
        .await?)
    }

    pub async fn fail_ingestion(&mut self, id: Uuid, code: &str) -> Result<(), AppError> {
        sqlx::query!(
            "UPDATE documents SET status = 'failed', error_code = $2 WHERE id = $1",
            id,
            code
        )
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    /// Replaces the document's chunks, so running a job twice leaves one set.
    /// Returns false if the document was deleted while the worker was busy.
    pub async fn finish_ingestion(
        &mut self,
        context: &TenantContext,
        id: Uuid,
        page_count: Option<i32>,
        embedding_model: &str,
        chunks: Vec<NewChunk>,
    ) -> Result<bool, AppError> {
        // This update also locks the row: a second worker on the same document waits
        // here and then sees, and replaces, the first one's chunks.
        let updated = sqlx::query!(
            "UPDATE documents SET status = 'ready', error_code = NULL, page_count = $2
             WHERE id = $1",
            id,
            page_count
        )
        .execute(&mut *self.tx)
        .await?;
        if updated.rows_affected() == 0 {
            return Ok(false);
        }
        sqlx::query!("DELETE FROM chunks WHERE document_id = $1", id)
            .execute(&mut *self.tx)
            .await?;

        let mut pages = Vec::with_capacity(chunks.len());
        let mut headings = Vec::with_capacity(chunks.len());
        let mut texts = Vec::with_capacity(chunks.len());
        let mut tokens = Vec::with_capacity(chunks.len());
        let mut embeddings = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            pages.push(chunk.page);
            headings.push(chunk.heading);
            texts.push(chunk.text);
            tokens.push(chunk.tokens);
            // pgvector reads the same notation as a JSON array.
            embeddings.push(serde_json::json!(chunk.embedding).to_string());
        }
        sqlx::query!(
            "INSERT INTO chunks (tenant_id, document_id, ordinal, page, heading, text,
                                 token_count, embedding, embedding_model)
             SELECT $1, $2, (ordinal - 1)::int, page, heading, text, tokens, embedding::vector, $3
             FROM unnest($4::int[], $5::text[], $6::text[], $7::int[], $8::text[])
                  WITH ORDINALITY AS t (page, heading, text, tokens, embedding, ordinal)",
            context.tenant_id,
            id,
            embedding_model,
            &pages as &[Option<i32>],
            &headings as &[Option<String>],
            &texts,
            &tokens,
            &embeddings
        )
        .execute(&mut *self.tx)
        .await?;
        Ok(true)
    }

    pub async fn commit(self) -> Result<(), AppError> {
        Ok(self.tx.commit().await?)
    }
}
