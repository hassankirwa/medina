//! PostgreSQL job queue. Uses database time for leases so workers agree on expiry.

use std::time::Duration;

use medina_application::ports::jobs::{ClaimedJob, JobQueue, QueueError};
use medina_domain::platform::jobs::FailureOutcome;
use medina_domain::shared::ids::JobId;
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// Longest stored error text; handler messages are truncated beyond this.
const MAX_ERROR_LEN: usize = 2000;

#[derive(Clone)]
pub struct PgJobQueue {
    pool: PgPool,
}

/// A job to enqueue.
#[derive(Debug, Clone)]
pub struct NewJob {
    pub kind: String,
    pub payload: serde_json::Value,
    pub payload_version: i32,
    pub max_attempts: i32,
    /// Same key enqueues once; a repeat returns the existing job's ID.
    pub dedupe_key: Option<String>,
    /// Not run before this time (database now when absent).
    pub run_after: Option<time::OffsetDateTime>,
}

impl NewJob {
    pub fn new(kind: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            kind: kind.into(),
            payload,
            payload_version: 1,
            max_attempts: 5,
            dedupe_key: None,
            run_after: None,
        }
    }
}

fn millis(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

fn queue_err(e: sqlx::Error) -> QueueError {
    QueueError(e.to_string())
}

fn truncate(s: &str) -> &str {
    match s.char_indices().nth(MAX_ERROR_LEN) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

impl PgJobQueue {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Enqueue within the caller's transaction, so the job commits with the business change.
    pub async fn enqueue<'c, E>(executor: E, job: &NewJob) -> Result<JobId, sqlx::Error>
    where
        E: sqlx::PgExecutor<'c>,
    {
        let id: Uuid = sqlx::query_scalar(
            r#"
            WITH inserted AS (
                INSERT INTO jobs (id, kind, payload, payload_version, max_attempts, dedupe_key,
                                  run_after)
                VALUES ($1, $2, $3, $4, $5, $6, COALESCE($7, now()))
                ON CONFLICT (dedupe_key) DO NOTHING
                RETURNING id
            )
            SELECT id FROM inserted
            UNION ALL
            SELECT id FROM jobs WHERE dedupe_key = $6 AND NOT EXISTS (SELECT 1 FROM inserted)
            "#,
        )
        .bind(JobId::new().as_uuid())
        .bind(&job.kind)
        .bind(&job.payload)
        .bind(job.payload_version)
        .bind(job.max_attempts)
        .bind(&job.dedupe_key)
        .bind(job.run_after)
        .fetch_one(executor)
        .await?;
        Ok(JobId::from_uuid(id))
    }
}

impl JobQueue for PgJobQueue {
    async fn reclaim_expired(&self) -> Result<u64, QueueError> {
        let result = sqlx::query(
            r#"
            UPDATE jobs
               SET status = CASE WHEN attempts >= max_attempts THEN 'dead'::job_status
                                 ELSE 'queued'::job_status END,
                   finished_at = CASE WHEN attempts >= max_attempts THEN now() END,
                   locked_by = NULL,
                   lease_expires_at = NULL,
                   last_error = 'lease expired before completion',
                   updated_at = now()
             WHERE status = 'running' AND lease_expires_at < now()
            "#,
        )
        .execute(&self.pool)
        .await
        .map_err(queue_err)?;
        Ok(result.rows_affected())
    }

    async fn claim(
        &self,
        worker_id: &str,
        lease: Duration,
    ) -> Result<Option<ClaimedJob>, QueueError> {
        let row = sqlx::query(
            r#"
            UPDATE jobs
               SET status = 'running',
                   attempts = attempts + 1,
                   locked_by = $1,
                   lease_expires_at = now() + ($2::bigint * interval '1 millisecond'),
                   updated_at = now()
             WHERE id = (
                    SELECT id FROM jobs
                     WHERE status = 'queued' AND run_after <= now()
                     ORDER BY run_after, id
                     FOR UPDATE SKIP LOCKED
                     LIMIT 1)
            RETURNING id, kind, payload, payload_version, attempts, max_attempts
            "#,
        )
        .bind(worker_id)
        .bind(millis(lease))
        .fetch_optional(&self.pool)
        .await
        .map_err(queue_err)?;

        row.map(|r| -> Result<ClaimedJob, sqlx::Error> {
            let attempts: i32 = r.try_get("attempts")?;
            let max_attempts: i32 = r.try_get("max_attempts")?;
            Ok(ClaimedJob {
                id: JobId::from_uuid(r.try_get("id")?),
                kind: r.try_get("kind")?,
                payload: r.try_get("payload")?,
                payload_version: r.try_get("payload_version")?,
                // Both columns are CHECK-constrained non-negative.
                attempts: u32::try_from(attempts).unwrap_or(0),
                max_attempts: u32::try_from(max_attempts).unwrap_or(1),
            })
        })
        .transpose()
        .map_err(queue_err)
    }

    async fn extend_lease(
        &self,
        id: JobId,
        worker_id: &str,
        lease: Duration,
    ) -> Result<bool, QueueError> {
        let result = sqlx::query(
            r#"
            UPDATE jobs
               SET lease_expires_at = now() + ($3::bigint * interval '1 millisecond'),
                   updated_at = now()
             WHERE id = $1 AND status = 'running' AND locked_by = $2
            "#,
        )
        .bind(id.as_uuid())
        .bind(worker_id)
        .bind(millis(lease))
        .execute(&self.pool)
        .await
        .map_err(queue_err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn complete(&self, id: JobId, worker_id: &str) -> Result<bool, QueueError> {
        let result = sqlx::query(
            r#"
            UPDATE jobs
               SET status = 'succeeded', locked_by = NULL, lease_expires_at = NULL,
                   last_error = NULL, finished_at = now(), updated_at = now()
             WHERE id = $1 AND status = 'running' AND locked_by = $2
            "#,
        )
        .bind(id.as_uuid())
        .bind(worker_id)
        .execute(&self.pool)
        .await
        .map_err(queue_err)?;
        Ok(result.rows_affected() == 1)
    }

    async fn fail(
        &self,
        id: JobId,
        worker_id: &str,
        outcome: FailureOutcome,
        error: &str,
    ) -> Result<bool, QueueError> {
        let (dead, retry_ms) = match outcome {
            FailureOutcome::Retry { after } => (false, millis(after)),
            FailureOutcome::DeadLetter => (true, 0),
        };
        let result = sqlx::query(
            r#"
            UPDATE jobs
               SET status = CASE WHEN $3 THEN 'dead'::job_status ELSE 'queued'::job_status END,
                   run_after = CASE WHEN $3 THEN run_after
                                    ELSE now() + ($4::bigint * interval '1 millisecond') END,
                   finished_at = CASE WHEN $3 THEN now() END,
                   locked_by = NULL, lease_expires_at = NULL,
                   last_error = $5, updated_at = now()
             WHERE id = $1 AND status = 'running' AND locked_by = $2
            "#,
        )
        .bind(id.as_uuid())
        .bind(worker_id)
        .bind(dead)
        .bind(retry_ms)
        .bind(truncate(error))
        .execute(&self.pool)
        .await
        .map_err(queue_err)?;
        Ok(result.rows_affected() == 1)
    }
}
