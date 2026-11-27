-- Increment 2d.R7: long import steps run in the background (ADR 0011, ADR 0003).
--
-- Drafting from a run and reviewing its drafts in a batch take about 20 s for the client's
-- 5,000-row list (2d.R6), too long for one request. A steward's request records the step
-- here and enqueues a job in the same transaction; the worker runs it as that steward and
-- records the result. A step is the evidence of who asked for what: kept, and fixed once
-- finished.

CREATE TYPE import_step_kind AS ENUM ('draft', 'submit', 'approve');
CREATE TYPE import_step_status AS ENUM ('queued', 'done', 'failed');

CREATE TABLE import_steps (
    id               uuid               PRIMARY KEY,
    organization_id  uuid               NOT NULL,
    run_id           uuid               NOT NULL,
    step             import_step_kind   NOT NULL,
    status           import_step_status NOT NULL DEFAULT 'queued',
    -- The run version the steward saw; drafting checks it again when it runs.
    expected_version integer            CHECK (expected_version > 0),
    -- The worker acts as this person, in this session, under this request ID.
    requested_by     uuid               NOT NULL REFERENCES users (id),
    session_id       text               CHECK (length(session_id) <= 200),
    request_id       text               CHECK (length(request_id) <= 200),
    requested_at     timestamptz        NOT NULL DEFAULT now(),
    finished_at      timestamptz,
    -- The draft summary, or the batch review, when done.
    result           jsonb,
    -- Stable code and message when the step was refused or could not run.
    error_code       text               CHECK (length(error_code) BETWEEN 1 AND 100),
    error_message    text               CHECK (length(error_message) BETWEEN 1 AND 2000),
    FOREIGN KEY (organization_id, run_id) REFERENCES import_runs (organization_id, id),
    CONSTRAINT import_steps_version_for_draft CHECK ((step = 'draft') = (expected_version IS NOT NULL)),
    CONSTRAINT import_steps_finished CHECK ((status = 'queued') = (finished_at IS NULL)),
    CONSTRAINT import_steps_result CHECK ((status = 'done') = (result IS NOT NULL)),
    CONSTRAINT import_steps_error CHECK (
        (status = 'failed') = (error_code IS NOT NULL AND error_message IS NOT NULL))
);

-- One step at a time per run: a second waits until the first has finished.
CREATE UNIQUE INDEX import_steps_one_queued ON import_steps (run_id) WHERE status = 'queued';
CREATE INDEX import_steps_by_run ON import_steps (organization_id, run_id, requested_at DESC);

-- Kept, and only a queued step changes: to done or failed, once.
CREATE FUNCTION guard_import_step() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'import steps are kept'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'import_steps_kept';
    END IF;
    IF OLD.status <> 'queued'
            OR (NEW.id, NEW.organization_id, NEW.run_id, NEW.step, NEW.expected_version,
                NEW.requested_by, NEW.session_id, NEW.request_id, NEW.requested_at)
            IS DISTINCT FROM (OLD.id, OLD.organization_id, OLD.run_id, OLD.step,
                OLD.expected_version, OLD.requested_by, OLD.session_id, OLD.request_id,
                OLD.requested_at) THEN
        RAISE EXCEPTION 'a finished import step, and what was asked, are fixed'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'import_steps_fixed';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER import_steps_guard BEFORE UPDATE OR DELETE ON import_steps
    FOR EACH ROW EXECUTE FUNCTION guard_import_step();
