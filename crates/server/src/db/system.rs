use anyhow::Result;
use sqlx::{PgPool, postgres::PgConnectOptions};
use uuid::Uuid;

use super::TenantContext;
use crate::error::AppError;

/// Any fixed number works; it only has to be the same for every setup attempt.
const SETUP_LOCK: i64 = 7_241_001;

/// Tables that are read before a tenant is known. Its role cannot read tenant tables.
#[derive(Clone)]
pub struct SystemDb {
    pub(super) pool: PgPool,
}

pub struct Session {
    pub tenant: TenantContext,
    pub user_id: Uuid,
    pub email: String,
    pub role: String,
}

pub struct Credentials {
    pub user_id: Uuid,
    pub password_hash: String,
}

impl SystemDb {
    pub async fn connect(options: PgConnectOptions) -> Result<Self> {
        let pool = super::connect(options).await?;
        Ok(Self { pool })
    }

    pub async fn ping(&self) -> Result<(), AppError> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Creates the first tenant and its owner, or fails if any user exists.
    pub async fn create_owner(&self, email: &str, password_hash: &str) -> Result<Uuid, AppError> {
        let mut tx = self.pool.begin().await?;
        // Two simultaneous setups would otherwise both see an empty table.
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(SETUP_LOCK)
            .execute(&mut *tx)
            .await?;
        if user_exists(&mut *tx).await? {
            return Err(AppError::SetupDone);
        }
        let user_id = sqlx::query_scalar!(
            "INSERT INTO users (email, password_hash) VALUES ($1, $2) RETURNING id",
            email,
            password_hash
        )
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query!(
            "WITH tenant AS (INSERT INTO tenants (name) VALUES ('Default') RETURNING id)
             INSERT INTO memberships (tenant_id, user_id, role) SELECT id, $1, 'owner' FROM tenant",
            user_id
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(user_id)
    }

    pub async fn is_set_up(&self) -> Result<bool, AppError> {
        Ok(user_exists(&self.pool).await?)
    }

    pub async fn credentials(&self, email: &str) -> Result<Option<Credentials>, AppError> {
        Ok(sqlx::query_as!(
            Credentials,
            "SELECT id AS user_id, password_hash FROM users WHERE email = $1",
            email
        )
        .fetch_optional(&self.pool)
        .await?)
    }

    /// Returns false if the user belongs to no tenant.
    pub async fn create_session(&self, user_id: Uuid, token_hash: &[u8]) -> Result<bool, AppError> {
        sqlx::query!("DELETE FROM sessions WHERE expires_at <= now()")
            .execute(&self.pool)
            .await?;
        let created = sqlx::query!(
            "INSERT INTO sessions (token_hash, user_id, tenant_id, expires_at)
             SELECT $1, user_id, tenant_id, now() + interval '30 days'
             FROM memberships WHERE user_id = $2 ORDER BY tenant_id LIMIT 1",
            token_hash,
            user_id
        )
        .execute(&self.pool)
        .await?;
        Ok(created.rows_affected() == 1)
    }

    pub async fn session(&self, token_hash: &[u8]) -> Result<Option<Session>, AppError> {
        let row = sqlx::query!(
            "SELECT s.tenant_id, s.user_id, u.email, m.role
             FROM sessions s
             JOIN users u ON u.id = s.user_id
             JOIN memberships m ON m.tenant_id = s.tenant_id AND m.user_id = s.user_id
             WHERE s.token_hash = $1 AND s.expires_at > now()",
            token_hash
        )
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| Session {
            tenant: TenantContext {
                tenant_id: row.tenant_id,
            },
            user_id: row.user_id,
            email: row.email,
            role: row.role,
        }))
    }

    pub async fn delete_session(&self, token_hash: &[u8]) -> Result<(), AppError> {
        sqlx::query!("DELETE FROM sessions WHERE token_hash = $1", token_hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

async fn user_exists<'e>(db: impl sqlx::PgExecutor<'e>) -> sqlx::Result<bool> {
    sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM users) AS "exists!""#)
        .fetch_one(db)
        .await
}
