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

#[derive(Serialize)]
pub struct Document {
    pub id: Uuid,
    pub name: String,
    pub status: String,
    pub page_count: Option<i32>,
    pub error_code: Option<String>,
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
            "SELECT id, name, status, page_count, error_code
             FROM documents ORDER BY created_at DESC, id LIMIT 500"
        )
        .fetch_all(&mut *self.tx)
        .await?)
    }
}
