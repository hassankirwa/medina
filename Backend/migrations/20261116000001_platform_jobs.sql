-- Durable background jobs with leases (PRD §16).
-- Delivery is at least once; handlers must be idempotent.

CREATE TYPE job_status AS ENUM ('queued', 'running', 'succeeded', 'dead');

CREATE TABLE jobs (
    id               uuid        PRIMARY KEY,
    kind             text        NOT NULL CHECK (length(kind) BETWEEN 1 AND 100),
    payload          jsonb       NOT NULL DEFAULT '{}'::jsonb,
    payload_version  integer     NOT NULL DEFAULT 1 CHECK (payload_version > 0),
    -- Optional caller-supplied key so the same logical job is enqueued once.
    dedupe_key       text        UNIQUE CHECK (dedupe_key IS NULL OR length(dedupe_key) BETWEEN 1 AND 200),
    status           job_status  NOT NULL DEFAULT 'queued',
    attempts         integer     NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts     integer     NOT NULL DEFAULT 5 CHECK (max_attempts BETWEEN 1 AND 100),
    run_after        timestamptz NOT NULL DEFAULT now(),
    locked_by        text,
    lease_expires_at timestamptz,
    last_error       text,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    finished_at      timestamptz,

    CONSTRAINT jobs_lease_matches_status CHECK (
        (status = 'running') = (locked_by IS NOT NULL AND lease_expires_at IS NOT NULL)
    ),
    CONSTRAINT jobs_finished_matches_status CHECK (
        (status IN ('succeeded', 'dead')) = (finished_at IS NOT NULL)
    )
);

CREATE INDEX jobs_claimable_idx ON jobs (run_after, id) WHERE status = 'queued';
CREATE INDEX jobs_running_lease_idx ON jobs (lease_expires_at) WHERE status = 'running';
CREATE INDEX jobs_dead_idx ON jobs (updated_at) WHERE status = 'dead';
