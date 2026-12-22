//! The ingestion queue. A claim is a lease: if the worker dies, the lease runs out
//! and another worker claims the job.

use uuid::Uuid;

use super::{SystemDb, TenantContext};
use crate::error::AppError;

pub struct Job {
    pub tenant: TenantContext,
    pub document_id: Uuid,
    /// Counts this claim too, so crashes use up attempts.
    pub attempts: i32,
    lock_token: Uuid,
}

impl SystemDb {
    pub async fn claim_job(&self) -> Result<Option<Job>, AppError> {
        let row = sqlx::query!(
            r#"UPDATE jobs
               SET attempts = attempts + 1, lock_token = gen_random_uuid(),
                   locked_until = now() + interval '60 seconds'
               WHERE document_id = (
                   SELECT document_id FROM jobs
                   WHERE run_after <= now() AND (locked_until IS NULL OR locked_until <= now())
                   ORDER BY run_after LIMIT 1
                   FOR UPDATE SKIP LOCKED)
               RETURNING document_id, tenant_id, attempts, lock_token AS "lock_token!""#
        )
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| Job {
            tenant: TenantContext {
                tenant_id: row.tenant_id,
            },
            document_id: row.document_id,
            attempts: row.attempts,
            lock_token: row.lock_token,
        }))
    }

    /// Returns false if the job now belongs to another worker or is gone.
    pub async fn renew_job(&self, job: &Job) -> Result<bool, AppError> {
        let renewed = sqlx::query!(
            "UPDATE jobs SET locked_until = now() + interval '60 seconds'
             WHERE document_id = $1 AND lock_token = $2",
            job.document_id,
            job.lock_token
        )
        .execute(&self.pool)
        .await?;
        Ok(renewed.rows_affected() == 1)
    }

    pub async fn finish_job(&self, job: &Job) -> Result<(), AppError> {
        sqlx::query!(
            "DELETE FROM jobs WHERE document_id = $1 AND lock_token = $2",
            job.document_id,
            job.lock_token
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn postpone_job(&self, job: &Job, seconds: f64) -> Result<(), AppError> {
        sqlx::query!(
            "UPDATE jobs SET locked_until = NULL, lock_token = NULL,
                             run_after = now() + make_interval(secs => $3)
             WHERE document_id = $1 AND lock_token = $2",
            job.document_id,
            job.lock_token,
            seconds
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
