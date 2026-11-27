# ADR 0003: Durable jobs in PostgreSQL

Status: accepted (2026-11-16)

## Decision
Background work uses the `jobs` table (migration `20261116000001`), not Redis or a broker (PRD §5, §16).

- **Enqueue** inside the business transaction (`PgJobQueue::enqueue` accepts any executor), so a job commits or rolls back with its cause. The optional `dedupe_key` makes enqueue idempotent.
- **Claim** with `FOR UPDATE SKIP LOCKED`. The claim increments `attempts` and sets `locked_by` and `lease_expires_at` from database time.
- **Heartbeat** extends the lease while the handler runs. If the extension fails, the worker has lost the job and its result is discarded.
- **Fencing:** complete, fail and extend all require `locked_by = worker_id`, so a late worker cannot overwrite a reclaimed job.
- **Reclaim:** expired leases are requeued, or dead-lettered once attempts are exhausted.
- **Retry:** bounded exponential backoff (`RetryPolicy`, a pure domain rule). Permanent failures and unknown job kinds are dead-lettered and never marked successful.
- Delivery is at least once, so handlers must be idempotent.

## Consequences
The first job kind is `imports.run_step` (increment 2d.R7): drafting and batch review of an import, run as the steward who asked. The reservation-expiry worker (increment 5) and the outbox relay will be job handlers. Dead-lettered jobs need an operator view and a requeue command, planned with increment 11 monitoring.
