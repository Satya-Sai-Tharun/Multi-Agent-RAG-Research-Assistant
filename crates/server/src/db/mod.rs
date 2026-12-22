//! All SQL lives here, and the connection pools do not leave this module.

mod conversations;
mod jobs;
mod migrate;
mod system;
mod tenant;
#[cfg(test)]
pub mod tests;

use std::time::Duration;

use anyhow::{Context, Result, ensure};
use sqlx::{
    PgExecutor, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use uuid::Uuid;

pub use conversations::{Citation, Conversation, NewAnswer, Passage, Trace};
pub use jobs::Job;
#[cfg(test)]
pub use migrate::MIGRATOR;
pub use migrate::migrate;
pub use system::{Session, SystemDb};
pub use tenant::{Db, Document, NewChunk, Source, TenantTx};

/// Proof that a request or job belongs to a tenant. Only this module can build
/// one, from a stored session or a claimed job.
pub struct TenantContext {
    tenant_id: Uuid,
}

impl TenantContext {
    pub fn id(&self) -> Uuid {
        self.tenant_id
    }
}

async fn connect(options: PgConnectOptions) -> Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options.options([("statement_timeout", "30s")]))
        .await
        .context("cannot connect to Postgres")?;
    refuse_unsafe_role(&pool).await?;
    Ok(pool)
}

/// Row-level security does nothing for superusers, BYPASSRLS roles and (once FORCE
/// is removed) table owners. Membership counts, because a member can SET ROLE.
async fn refuse_unsafe_role<'e>(db: impl PgExecutor<'e>) -> Result<()> {
    let role = sqlx::query!(
        r#"SELECT current_user::text AS "name!",
            (EXISTS (SELECT 1 FROM pg_roles
                     WHERE (rolsuper OR rolbypassrls)
                       AND pg_has_role(current_user, oid, 'MEMBER'))
             OR EXISTS (SELECT 1 FROM pg_class
                        WHERE relnamespace = 'public'::regnamespace AND relkind IN ('r', 'p')
                          AND pg_has_role(current_user, relowner, 'MEMBER'))) AS "unsafe!""#
    )
    .fetch_one(db)
    .await?;
    ensure!(
        !role.r#unsafe,
        "refusing to start: the database role {} can bypass row-level security",
        role.name
    );
    Ok(())
}
