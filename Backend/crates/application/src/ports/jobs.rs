use std::time::Duration;

use medina_domain::platform::jobs::FailureOutcome;
use medina_domain::shared::ids::JobId;

/// A job leased to one worker.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimedJob {
    pub id: JobId,
    pub kind: String,
    pub payload: serde_json::Value,
    pub payload_version: i32,
    /// Attempts made so far, including this one.
    pub attempts: u32,
    pub max_attempts: u32,
}

#[derive(Debug, thiserror::Error)]
#[error("job queue unavailable: {0}")]
pub struct QueueError(pub String);

/// Durable job storage with leases. Every mutation is fenced by `worker_id`:
/// a worker whose lease was reclaimed cannot complete or fail the job.
pub trait JobQueue: Send + Sync {
    /// Requeue (or dead-letter, if attempts are exhausted) jobs whose lease expired.
    fn reclaim_expired(&self) -> impl Future<Output = Result<u64, QueueError>> + Send;

    fn claim(
        &self,
        worker_id: &str,
        lease: Duration,
    ) -> impl Future<Output = Result<Option<ClaimedJob>, QueueError>> + Send;

    /// Returns `false` if this worker no longer holds the lease.
    fn extend_lease(
        &self,
        id: JobId,
        worker_id: &str,
        lease: Duration,
    ) -> impl Future<Output = Result<bool, QueueError>> + Send;

    /// Returns `false` if this worker no longer holds the lease.
    fn complete(
        &self,
        id: JobId,
        worker_id: &str,
    ) -> impl Future<Output = Result<bool, QueueError>> + Send;

    /// Returns `false` if this worker no longer holds the lease.
    fn fail(
        &self,
        id: JobId,
        worker_id: &str,
        outcome: FailureOutcome,
        error: &str,
    ) -> impl Future<Output = Result<bool, QueueError>> + Send;
}
