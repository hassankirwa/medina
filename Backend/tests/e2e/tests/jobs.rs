use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use medina_application::jobs::{
    HandlerFuture, JobFailure, JobHandler, JobRunner, RunnerConfig, TickOutcome,
};
use medina_application::ports::jobs::{ClaimedJob, JobQueue};
use medina_domain::platform::jobs::RetryPolicy;
use medina_domain::shared::ids::JobId;
use medina_infrastructure::postgres::jobs::{NewJob, PgJobQueue};
use serde_json::json;
use sqlx::PgPool;

struct Scripted {
    kind: &'static str,
    calls: AtomicU32,
    result: fn(u32) -> Result<(), JobFailure>,
}

impl JobHandler for Scripted {
    fn kind(&self) -> &'static str {
        self.kind
    }
    fn handle<'a>(&'a self, _job: &'a ClaimedJob) -> HandlerFuture<'a> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        let result = (self.result)(n);
        Box::pin(async move { result })
    }
}

fn config(worker: &str) -> RunnerConfig {
    RunnerConfig {
        worker_id: worker.into(),
        lease: Duration::from_secs(30),
        heartbeat: Duration::from_secs(10),
        retry: RetryPolicy {
            base: Duration::from_secs(60),
            max: Duration::from_secs(600),
        },
    }
}

async fn status(pool: &PgPool, id: JobId) -> (String, i32, Option<String>, bool) {
    sqlx::query_as(
        "SELECT status::text, attempts, last_error, finished_at IS NOT NULL FROM jobs WHERE id = $1",
    )
    .bind(id.as_uuid())
    .fetch_one(pool)
    .await
    .expect("job row")
}

#[sqlx::test(migrations = "../../migrations")]
async fn successful_job_is_marked_succeeded(pool: PgPool) {
    let id = PgJobQueue::enqueue(&pool, &NewJob::new("echo", json!({"n": 1})))
        .await
        .unwrap();
    let handler = Arc::new(Scripted {
        kind: "echo",
        calls: AtomicU32::new(0),
        result: |_| Ok(()),
    });
    let runner =
        JobRunner::new(PgJobQueue::new(pool.clone()), config("w1")).register(handler.clone());

    assert_eq!(runner.tick().await.unwrap(), TickOutcome::Succeeded(id));
    assert_eq!(runner.tick().await.unwrap(), TickOutcome::Idle);
    assert_eq!(handler.calls.load(Ordering::SeqCst), 1);
    assert_eq!(status(&pool, id).await, ("succeeded".into(), 1, None, true));
}

#[sqlx::test(migrations = "../../migrations")]
async fn unknown_kind_is_dead_lettered_not_faked(pool: PgPool) {
    let id = PgJobQueue::enqueue(&pool, &NewJob::new("unregistered", json!({})))
        .await
        .unwrap();
    let runner = JobRunner::new(PgJobQueue::new(pool.clone()), config("w1"));

    assert_eq!(runner.tick().await.unwrap(), TickOutcome::DeadLettered(id));
    let (st, attempts, err, finished) = status(&pool, id).await;
    assert_eq!((st.as_str(), attempts, finished), ("dead", 1, true));
    assert!(err.unwrap().contains("no handler registered"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn transient_failure_requeues_with_backoff(pool: PgPool) {
    let id = PgJobQueue::enqueue(&pool, &NewJob::new("flaky", json!({})))
        .await
        .unwrap();
    let handler = Arc::new(Scripted {
        kind: "flaky",
        calls: AtomicU32::new(0),
        result: |_| Err(JobFailure::transient("upstream timeout")),
    });
    let runner = JobRunner::new(PgJobQueue::new(pool.clone()), config("w1")).register(handler);

    assert_eq!(runner.tick().await.unwrap(), TickOutcome::Retried(id));
    // Backoff puts run_after in the future, so it is not immediately claimable.
    assert_eq!(runner.tick().await.unwrap(), TickOutcome::Idle);
    let (st, attempts, err, finished) = status(&pool, id).await;
    assert_eq!((st.as_str(), attempts, finished), ("queued", 1, false));
    assert_eq!(err.as_deref(), Some("upstream timeout"));
    let delayed: bool = sqlx::query_scalar(
        "SELECT run_after > now() + interval '50 seconds' FROM jobs WHERE id = $1",
    )
    .bind(id.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(delayed);
}

#[sqlx::test(migrations = "../../migrations")]
async fn exhausted_attempts_dead_letter(pool: PgPool) {
    let mut job = NewJob::new("flaky", json!({}));
    job.max_attempts = 2;
    let id = PgJobQueue::enqueue(&pool, &job).await.unwrap();
    let handler = Arc::new(Scripted {
        kind: "flaky",
        calls: AtomicU32::new(0),
        result: |_| Err(JobFailure::transient("still failing")),
    });
    let runner = JobRunner::new(PgJobQueue::new(pool.clone()), config("w1")).register(handler);

    assert_eq!(runner.tick().await.unwrap(), TickOutcome::Retried(id));
    sqlx::query("UPDATE jobs SET run_after = now() WHERE id = $1")
        .bind(id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(runner.tick().await.unwrap(), TickOutcome::DeadLettered(id));
    assert_eq!(status(&pool, id).await.0, "dead");
}

#[sqlx::test(migrations = "../../migrations")]
async fn permanent_failure_dead_letters_immediately(pool: PgPool) {
    let id = PgJobQueue::enqueue(&pool, &NewJob::new("bad", json!({})))
        .await
        .unwrap();
    let handler = Arc::new(Scripted {
        kind: "bad",
        calls: AtomicU32::new(0),
        result: |_| Err(JobFailure::permanent("invalid payload")),
    });
    let runner = JobRunner::new(PgJobQueue::new(pool.clone()), config("w1")).register(handler);
    assert_eq!(runner.tick().await.unwrap(), TickOutcome::DeadLettered(id));
}

#[sqlx::test(migrations = "../../migrations")]
async fn dedupe_key_enqueues_once(pool: PgPool) {
    let mut job = NewJob::new("echo", json!({}));
    job.dedupe_key = Some("order-123-expiry".into());
    let a = PgJobQueue::enqueue(&pool, &job).await.unwrap();
    let b = PgJobQueue::enqueue(&pool, &job).await.unwrap();
    assert_eq!(a, b);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_workers_never_claim_the_same_job(pool: PgPool) {
    let mut expected = HashSet::new();
    for i in 0..40 {
        expected.insert(
            PgJobQueue::enqueue(&pool, &NewJob::new("echo", json!({"i": i})))
                .await
                .unwrap(),
        );
    }

    let mut tasks = Vec::new();
    for w in 0..8 {
        let queue = PgJobQueue::new(pool.clone());
        tasks.push(tokio::spawn(async move {
            let worker = format!("w{w}");
            let mut claimed = Vec::new();
            while let Some(job) = queue.claim(&worker, Duration::from_secs(30)).await.unwrap() {
                claimed.push(job.id);
            }
            claimed
        }));
    }
    let mut all = Vec::new();
    for t in tasks {
        all.extend(t.await.unwrap());
    }
    let unique: HashSet<_> = all.iter().copied().collect();
    assert_eq!(all.len(), 40, "every job claimed exactly once");
    assert_eq!(unique, expected);
}

#[sqlx::test(migrations = "../../migrations")]
async fn expired_lease_is_reclaimed_and_old_worker_is_fenced(pool: PgPool) {
    let queue = PgJobQueue::new(pool.clone());
    let id = PgJobQueue::enqueue(&pool, &NewJob::new("echo", json!({})))
        .await
        .unwrap();

    let first = queue
        .claim("old", Duration::from_secs(30))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.id, id);
    sqlx::query("UPDATE jobs SET lease_expires_at = now() - interval '1 second' WHERE id = $1")
        .bind(id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(queue.reclaim_expired().await.unwrap(), 1);
    let second = queue
        .claim("new", Duration::from_secs(30))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((second.id, second.attempts), (id, 2));

    // The old worker's late result must not overwrite the new lease holder.
    assert!(!queue.complete(id, "old").await.unwrap());
    assert!(
        !queue
            .extend_lease(id, "old", Duration::from_secs(30))
            .await
            .unwrap()
    );
    assert!(queue.complete(id, "new").await.unwrap());
}

#[sqlx::test(migrations = "../../migrations")]
async fn expired_lease_on_last_attempt_dead_letters(pool: PgPool) {
    let queue = PgJobQueue::new(pool.clone());
    let mut job = NewJob::new("echo", json!({}));
    job.max_attempts = 1;
    let id = PgJobQueue::enqueue(&pool, &job).await.unwrap();
    queue
        .claim("w", Duration::from_secs(30))
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE jobs SET lease_expires_at = now() - interval '1 second' WHERE id = $1")
        .bind(id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();

    queue.reclaim_expired().await.unwrap();
    assert_eq!(status(&pool, id).await.0, "dead");
}

#[sqlx::test(migrations = "../../migrations")]
async fn schema_rejects_running_job_without_lease(pool: PgPool) {
    let err = sqlx::query(
        "INSERT INTO jobs (id, kind, status) VALUES (gen_random_uuid(), 'x', 'running')",
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(err.to_string().contains("jobs_lease_matches_status"));
}

struct Slow;

impl JobHandler for Slow {
    fn kind(&self) -> &'static str {
        "slow"
    }
    fn handle<'a>(&'a self, _job: &'a ClaimedJob) -> HandlerFuture<'a> {
        Box::pin(async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            Ok(())
        })
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn heartbeat_extends_lease_and_detects_takeover(pool: PgPool) {
    let id = PgJobQueue::enqueue(&pool, &NewJob::new("slow", json!({})))
        .await
        .unwrap();
    let mut cfg = config("w1");
    cfg.lease = Duration::from_secs(5);
    cfg.heartbeat = Duration::from_millis(100);
    let runner = JobRunner::new(PgJobQueue::new(pool.clone()), cfg).register(Arc::new(Slow));

    let hijack = {
        let pool = pool.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            sqlx::query("UPDATE jobs SET locked_by = 'other' WHERE id = $1")
                .bind(id.as_uuid())
                .execute(&pool)
                .await
                .unwrap();
        })
    };
    assert_eq!(runner.tick().await.unwrap(), TickOutcome::LeaseLost(id));
    hijack.await.unwrap();
    let (st, ..) = status(&pool, id).await;
    assert_eq!(st, "running", "the new lease holder's state is untouched");
}
