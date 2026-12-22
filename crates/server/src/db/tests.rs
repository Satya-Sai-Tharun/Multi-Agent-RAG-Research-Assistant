//! Isolation tests against a real Postgres. DATABASE_URL must name a superuser;
//! sqlx creates and drops a database for each test.

use sqlx::{AssertSqlSafe, Executor, PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

use super::{Db, MIGRATOR, SystemDb, TenantContext, refuse_unsafe_role};

/// Tables that belong to rag_system. Every other table must be isolated by tenant.
const SYSTEM_TABLES: [&str; 6] = [
    "jobs",
    "_sqlx_migrations",
    "tenants",
    "users",
    "memberships",
    "sessions",
];
const TENANT_TABLES: [&str; 6] = [
    "chunks",
    "citations",
    "conversations",
    "documents",
    "messages",
    "query_traces",
];

/// One connection, so a setting that leaked from one transaction would reach the next.
async fn pool_as(owner: &PgPool, role: &'static str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(1)
        .after_connect(move |connection, _| {
            Box::pin(async move {
                connection
                    .execute(AssertSqlSafe(format!("SET ROLE {role}")))
                    .await?;
                Ok(())
            })
        })
        .connect_with((*owner.connect_options()).clone())
        .await
        .unwrap()
}

pub async fn databases(owner: &PgPool) -> (Db, SystemDb) {
    let db = Db {
        pool: pool_as(owner, "rag_app").await,
    };
    let system = SystemDb {
        pool: pool_as(owner, "rag_system").await,
    };
    (db, system)
}

/// A tenant with one row in every tenant table.
pub async fn tenant_with_data(owner: &PgPool, name: &str) -> TenantContext {
    let tenant_id: Uuid = sqlx::query_scalar("INSERT INTO tenants (name) VALUES ($1) RETURNING id")
        .bind(name)
        .fetch_one(owner)
        .await
        .unwrap();
    sqlx::query(
        "WITH d AS (INSERT INTO documents (tenant_id, name, source_kind, content_hash)
                    VALUES ($1, $2, 'upload', 'hash') RETURNING tenant_id, id)
         INSERT INTO chunks (tenant_id, document_id, ordinal, text, token_count, embedding, embedding_model)
         SELECT tenant_id, id, 0, 'text', 1, array_fill(0, ARRAY[768])::vector, 'm' FROM d",
    )
    .bind(tenant_id)
    .bind(name)
    .execute(owner)
    .await
    .unwrap();
    sqlx::query(
        "WITH u AS (INSERT INTO users (email, password_hash) VALUES ($2 || '@test', 'x') RETURNING id),
              m AS (INSERT INTO memberships (tenant_id, user_id, role) SELECT $1, id, 'member' FROM u)
         INSERT INTO conversations (tenant_id, user_id, title) SELECT $1, id, 'title' FROM u",
    )
    .bind(tenant_id)
    .bind(name)
    .execute(owner)
    .await
    .unwrap();
    for sql in [
        "INSERT INTO messages (tenant_id, conversation_id, role, content, status)
         SELECT tenant_id, id, 'assistant', 'text', 'complete' FROM conversations WHERE tenant_id = $1",
        "INSERT INTO citations (tenant_id, message_id, marker, chunk_id, document_id, document_name, quote)
         SELECT m.tenant_id, m.id, 1, gen_random_uuid(), d.id, d.name, 'quote'
         FROM messages m JOIN documents d USING (tenant_id) WHERE tenant_id = $1",
        "INSERT INTO query_traces (tenant_id, message_id, stage, duration_ms, detail)
         SELECT tenant_id, id, 'search', 1, '{}' FROM messages WHERE tenant_id = $1",
    ] {
        sqlx::query(sql).bind(tenant_id).execute(owner).await.unwrap();
    }
    TenantContext { tenant_id }
}

fn postgres_code(error: sqlx::Error) -> String {
    error
        .as_database_error()
        .unwrap()
        .code()
        .unwrap()
        .into_owned()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn every_table_is_a_known_system_table_or_forces_rls(owner: PgPool) {
    let tables: Vec<(String, bool, i64)> = sqlx::query_as(
        "SELECT relname::text, relrowsecurity AND relforcerowsecurity,
                (SELECT count(*) FROM pg_policy WHERE polrelid = pg_class.oid)
         FROM pg_class WHERE relnamespace = 'public'::regnamespace AND relkind IN ('r', 'p')
         ORDER BY relname",
    )
    .fetch_all(&owner)
    .await
    .unwrap();
    let tenant_tables: Vec<_> = tables
        .iter()
        .filter(|(name, ..)| !SYSTEM_TABLES.contains(&name.as_str()))
        .collect();
    for (name, forced, policies) in &tenant_tables {
        assert!(forced, "{name} does not force row-level security");
        assert_eq!(*policies, 1, "{name} must have exactly one policy");
    }
    // A new table must also be added to the tests below.
    let names: Vec<_> = tenant_tables
        .iter()
        .map(|(name, ..)| name.as_str())
        .collect();
    assert_eq!(names, TENANT_TABLES);
}

/// None of these statements filter by tenant, so only row-level security protects the rows.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_tenant_cannot_reach_another_tenants_rows(owner: PgPool) {
    let (db, _) = databases(&owner).await;
    let a = tenant_with_data(&owner, "a").await;
    let b = tenant_with_data(&owner, "b").await;

    for table in TENANT_TABLES {
        let sql = |statement: &str| AssertSqlSafe(statement.replace("{t}", table));

        let mut tx = db.tenant(&b).await.unwrap();
        let seen: Vec<Uuid> = sqlx::query_scalar(sql("SELECT tenant_id FROM {t}"))
            .fetch_all(&mut *tx.tx)
            .await
            .unwrap();
        assert_eq!(seen, [b.tenant_id], "{table}: read");

        let updated = sqlx::query(sql(
            "UPDATE {t} SET tenant_id = tenant_id WHERE tenant_id = $1",
        ))
        .bind(a.tenant_id)
        .execute(&mut *tx.tx)
        .await
        .unwrap();
        assert_eq!(updated.rows_affected(), 0, "{table}: update");

        let deleted = sqlx::query(sql("DELETE FROM {t}"))
            .execute(&mut *tx.tx)
            .await
            .unwrap();
        assert_eq!(deleted.rows_affected(), 1, "{table}: delete");
        tx.tx.rollback().await.unwrap();

        // Moving a row to tenant A is an insert as tenant A.
        let mut tx = db.tenant(&b).await.unwrap();
        let moved = sqlx::query(sql("UPDATE {t} SET tenant_id = $1"))
            .bind(a.tenant_id)
            .execute(&mut *tx.tx)
            .await;
        assert_eq!(postgres_code(moved.unwrap_err()), "42501", "{table}: move");
    }

    let document = "INSERT INTO documents (tenant_id, name, source_kind, content_hash)
                    VALUES ($1, 'x', 'upload', 'other')";
    let chunk = "INSERT INTO chunks (tenant_id, document_id, ordinal, text, token_count, embedding, embedding_model)
                 VALUES ($1, gen_random_uuid(), 1, 'x', 1, array_fill(0, ARRAY[768])::vector, 'm')";
    let conversation = "INSERT INTO conversations (tenant_id, user_id, title)
                        VALUES ($1, gen_random_uuid(), 'x')";
    let message = "INSERT INTO messages (tenant_id, conversation_id, role, content, status)
                   VALUES ($1, gen_random_uuid(), 'user', 'x', 'complete')";
    let citation = "INSERT INTO citations (tenant_id, message_id, marker, chunk_id, document_id,
                                           document_name, quote)
                    VALUES ($1, gen_random_uuid(), 1, gen_random_uuid(), gen_random_uuid(), 'x', 'x')";
    let trace = "INSERT INTO query_traces (tenant_id, message_id, stage, duration_ms, detail)
                 VALUES ($1, gen_random_uuid(), 'x', 1, '{}')";
    for insert in [document, chunk, conversation, message, citation, trace] {
        let mut tx = db.tenant(&b).await.unwrap();
        let result = sqlx::query(insert)
            .bind(a.tenant_id)
            .execute(&mut *tx.tx)
            .await;
        assert_eq!(postgres_code(result.unwrap_err()), "42501", "{insert}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_chunk_cannot_point_at_another_tenants_document(owner: PgPool) {
    let (db, _) = databases(&owner).await;
    let a = tenant_with_data(&owner, "a").await;
    let b = tenant_with_data(&owner, "b").await;
    let document_of_a: Uuid = sqlx::query_scalar("SELECT id FROM documents WHERE tenant_id = $1")
        .bind(a.tenant_id)
        .fetch_one(&owner)
        .await
        .unwrap();
    let mut tx = db.tenant(&b).await.unwrap();
    let result = sqlx::query(
        "INSERT INTO chunks (tenant_id, document_id, ordinal, text, token_count, embedding, embedding_model) VALUES ($1, $2, 1, 'x', 1, array_fill(0, ARRAY[768])::vector, 'm')",
    )
    .bind(b.tenant_id)
    .bind(document_of_a)
    .execute(&mut *tx.tx)
    .await;
    assert_eq!(postgres_code(result.unwrap_err()), "23503");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn no_tenant_means_no_rows_even_on_a_reused_connection(owner: PgPool) {
    let (db, _) = databases(&owner).await;
    let a = tenant_with_data(&owner, "a").await;
    let count =
        || sqlx::query_scalar::<_, i64>("SELECT count(*) FROM documents").fetch_one(&db.pool);

    assert_eq!(count().await.unwrap(), 0, "never set");
    let mut tx = db.tenant(&a).await.unwrap();
    assert_eq!(tx.documents().await.unwrap().len(), 1);
    tx.tx.commit().await.unwrap();
    assert_eq!(count().await.unwrap(), 0, "set in an earlier transaction");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn each_role_is_locked_out_of_the_others_tables(owner: PgPool) {
    let (db, system) = databases(&owner).await;
    for (pool, tables) in [
        (&db.pool, &SYSTEM_TABLES[..]),
        (&system.pool, &TENANT_TABLES[..]),
    ] {
        for table in tables {
            let result = pool
                .execute(AssertSqlSafe(format!("SELECT 1 FROM {table}")))
                .await;
            assert_eq!(postgres_code(result.unwrap_err()), "42501", "{table}");
        }
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn startup_refuses_a_role_that_can_bypass_rls(owner: PgPool) {
    let (db, system) = databases(&owner).await;
    refuse_unsafe_role(&db.pool).await.unwrap();
    refuse_unsafe_role(&system.pool).await.unwrap();
    assert!(refuse_unsafe_role(&owner).await.is_err(), "superuser");

    // Roles are shared by the whole cluster, so these are created and rolled back.
    for setup in [
        "CREATE ROLE rag_test_bypass BYPASSRLS; SET LOCAL ROLE rag_test_bypass",
        "CREATE ROLE rag_test_bypass BYPASSRLS; CREATE ROLE rag_test_member IN ROLE rag_test_bypass;
         SET LOCAL ROLE rag_test_member",
        "CREATE ROLE rag_test_owner; ALTER TABLE documents OWNER TO rag_test_owner;
         SET LOCAL ROLE rag_test_owner",
    ] {
        let mut tx = owner.begin().await.unwrap();
        tx.execute(sqlx::raw_sql(setup)).await.unwrap();
        assert!(refuse_unsafe_role(&mut *tx).await.is_err(), "{setup}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_tenant_cannot_queue_work_for_another(owner: PgPool) {
    let (db, system) = databases(&owner).await;
    let a = tenant_with_data(&owner, "a").await;
    let b = tenant_with_data(&owner, "b").await;
    let document_of_a: Uuid = sqlx::query_scalar("SELECT id FROM documents WHERE tenant_id = $1")
        .bind(a.tenant_id)
        .fetch_one(&owner)
        .await
        .unwrap();
    // 42501: refused by the policy. 23503: no such document in tenant B.
    for (tenant, expected) in [(&a, "42501"), (&b, "23503")] {
        let mut tx = db.tenant(&b).await.unwrap();
        let result = sqlx::query("INSERT INTO jobs (document_id, tenant_id) VALUES ($1, $2)")
            .bind(document_of_a)
            .bind(tenant.tenant_id)
            .execute(&mut *tx.tx)
            .await;
        assert_eq!(postgres_code(result.unwrap_err()), expected);
    }
    assert!(system.claim_job().await.unwrap().is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_job_has_one_owner_at_a_time(owner: PgPool) {
    let (_, system) = databases(&owner).await;
    tenant_with_data(&owner, "a").await;
    sqlx::query("INSERT INTO jobs (document_id, tenant_id) SELECT id, tenant_id FROM documents")
        .execute(&owner)
        .await
        .unwrap();
    let first = system.claim_job().await.unwrap().unwrap();
    assert!(system.claim_job().await.unwrap().is_none(), "still leased");
    assert!(system.renew_job(&first).await.unwrap());

    sqlx::query("UPDATE jobs SET locked_until = now()")
        .execute(&owner)
        .await
        .unwrap();
    let second = system.claim_job().await.unwrap().unwrap();
    assert_eq!((first.attempts, second.attempts), (1, 2));

    // The first worker is only slow, not dead. It must not disturb the second.
    assert!(!system.renew_job(&first).await.unwrap());
    system.finish_job(&first).await.unwrap();
    system.postpone_job(&first, 0.0).await.unwrap();
    assert!(system.renew_job(&second).await.unwrap());

    system.postpone_job(&second, 60.0).await.unwrap();
    assert!(system.claim_job().await.unwrap().is_none(), "postponed");
}
