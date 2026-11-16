//! Durable job execution: claim, run with lease heartbeat, record the outcome.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use medina_domain::platform::jobs::{FailureKind, FailureOutcome, RetryPolicy};
use medina_domain::shared::ids::JobId;

use crate::ports::jobs::{ClaimedJob, JobQueue, QueueError};

/// Handler failure. Transient failures are retried with backoff; permanent ones dead-letter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobFailure {
    pub kind: FailureKind,
    pub message: String,
}

impl JobFailure {
    pub fn transient(message: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::Transient,
            message: message.into(),
        }
    }
    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::Permanent,
            message: message.into(),
        }
    }
}

pub type HandlerFuture<'a> = Pin<Box<dyn Future<Output = Result<(), JobFailure>> + Send + 'a>>;

/// Executes one job kind. Handlers must be idempotent: delivery is at least once.
pub trait JobHandler: Send + Sync {
    fn kind(&self) -> &'static str;
    fn handle<'a>(&'a self, job: &'a ClaimedJob) -> HandlerFuture<'a>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickOutcome {
    Idle,
    Succeeded(JobId),
    Retried(JobId),
    DeadLettered(JobId),
    /// Another worker reclaimed the job; this worker's result was discarded.
    LeaseLost(JobId),
}

#[derive(Debug, Clone)]
pub struct RunnerConfig {
    pub worker_id: String,
    pub lease: Duration,
    pub heartbeat: Duration,
    pub retry: RetryPolicy,
}

pub struct JobRunner<Q> {
    queue: Q,
    handlers: HashMap<&'static str, Arc<dyn JobHandler>>,
    config: RunnerConfig,
}

impl<Q: JobQueue> JobRunner<Q> {
    pub fn new(queue: Q, config: RunnerConfig) -> Self {
        Self {
            queue,
            handlers: HashMap::new(),
            config,
        }
    }

    pub fn register(mut self, handler: Arc<dyn JobHandler>) -> Self {
        self.handlers.insert(handler.kind(), handler);
        self
    }

    pub fn registered_kinds(&self) -> Vec<&'static str> {
        let mut kinds: Vec<_> = self.handlers.keys().copied().collect();
        kinds.sort_unstable();
        kinds
    }

    /// Reclaim expired leases, then claim and run at most one job.
    pub async fn tick(&self) -> Result<TickOutcome, QueueError> {
        let reclaimed = self.queue.reclaim_expired().await?;
        if reclaimed > 0 {
            tracing::warn!(reclaimed, "reclaimed jobs with expired leases");
        }

        let worker = self.config.worker_id.as_str();
        let Some(job) = self.queue.claim(worker, self.config.lease).await? else {
            return Ok(TickOutcome::Idle);
        };
        let span =
            tracing::info_span!("job", job_id = %job.id, kind = %job.kind, attempt = job.attempts);
        let _enter = span.enter();

        let result = match self.handlers.get(job.kind.as_str()) {
            None => Err(JobFailure::permanent(format!(
                "no handler registered for job kind '{}'",
                job.kind
            ))),
            Some(handler) => match self.run_with_heartbeat(handler.as_ref(), &job).await? {
                Some(result) => result,
                None => {
                    tracing::warn!("lease lost while running; result discarded");
                    return Ok(TickOutcome::LeaseLost(job.id));
                }
            },
        };

        match result {
            Ok(()) => {
                if self.queue.complete(job.id, worker).await? {
                    tracing::info!("job succeeded");
                    Ok(TickOutcome::Succeeded(job.id))
                } else {
                    Ok(TickOutcome::LeaseLost(job.id))
                }
            }
            Err(failure) => {
                let outcome =
                    self.config
                        .retry
                        .outcome(failure.kind, job.attempts, job.max_attempts);
                if !self
                    .queue
                    .fail(job.id, worker, outcome, &failure.message)
                    .await?
                {
                    return Ok(TickOutcome::LeaseLost(job.id));
                }
                match outcome {
                    FailureOutcome::Retry { after } => {
                        tracing::warn!(error = %failure.message, retry_in_secs = after.as_secs(), "job failed; will retry");
                        Ok(TickOutcome::Retried(job.id))
                    }
                    FailureOutcome::DeadLetter => {
                        tracing::error!(error = %failure.message, "job dead-lettered");
                        Ok(TickOutcome::DeadLettered(job.id))
                    }
                }
            }
        }
    }

    /// Runs the handler, extending the lease periodically. `None` means the lease was lost.
    async fn run_with_heartbeat(
        &self,
        handler: &dyn JobHandler,
        job: &ClaimedJob,
    ) -> Result<Option<Result<(), JobFailure>>, QueueError> {
        let work = handler.handle(job);
        tokio::pin!(work);
        let mut heartbeat = tokio::time::interval(self.config.heartbeat);
        heartbeat.tick().await; // first tick completes immediately
        loop {
            tokio::select! {
                result = &mut work => return Ok(Some(result)),
                _ = heartbeat.tick() => {
                    let held = self
                        .queue
                        .extend_lease(job.id, &self.config.worker_id, self.config.lease)
                        .await?;
                    if !held {
                        return Ok(None);
                    }
                }
            }
        }
    }
}
