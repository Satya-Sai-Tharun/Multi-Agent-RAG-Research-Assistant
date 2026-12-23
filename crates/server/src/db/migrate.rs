use anyhow::{Context, Result};
use sqlx::{AssertSqlSafe, ConnectOptions, PgConnection, migrate::Migrator};

use crate::config::MigrateConfig;

pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

pub async fn migrate(config: MigrateConfig) -> Result<()> {
    // Statement logging is off because ALTER ROLE carries a password.
    let mut db = config
        .owner_db
        .disable_statement_logging()
        .connect()
        .await
        .context("cannot connect to Postgres as the owner")?;
    MIGRATOR.run(&mut db).await.context("migration failed")?;
    set_password(&mut db, "rag_app", &config.app_password).await?;
    set_password(&mut db, "rag_system", &config.system_password).await
}

async fn set_password(db: &mut PgConnection, role: &str, password: &str) -> Result<()> {
    // ALTER ROLE takes no parameters, so Postgres does the quoting.
    let statement: String =
        sqlx::query_scalar("SELECT format('ALTER ROLE %I PASSWORD %L', $1, $2)")
            .bind(role)
            .bind(password)
            .fetch_one(&mut *db)
            .await?;
    sqlx::query(AssertSqlSafe(statement))
        .execute(db)
        .await
        .with_context(|| format!("cannot set the password of {role}"))?;
    Ok(())
}
