-- Increment 2d.R3: reviewed dosage-form mappings and parse results (ADR 0011 decision 4).
--
-- A steward proposes what one dosage-form wording means (a medicine's form, route and
-- release type; a device; other goods; or "always review"), and a second steward approves
-- it. Parsing a staged run reads only approved mappings and writes, per row, either a
-- candidate or its review reasons. Raw rows stay untouched (import_rows is append-only).

CREATE TYPE form_mapping_outcome AS ENUM ('medicine', 'device', 'other', 'review');
CREATE TYPE form_mapping_status AS ENUM ('proposed', 'approved', 'retired');

CREATE TABLE import_form_mappings (
    id              uuid                 PRIMARY KEY,
    organization_id uuid                 NOT NULL REFERENCES organizations (id),
    -- normalize_name(wording): lower case, punctuation as single spaces.
    wording_key     text                 NOT NULL CHECK (length(wording_key) BETWEEN 1 AND 200
                                                         AND wording_key = btrim(wording_key)),
    -- The wording as a steward saw it, for display.
    wording         text                 NOT NULL CHECK (length(wording) BETWEEN 1 AND 200),
    outcome         form_mapping_outcome NOT NULL,
    dosage_form     dosage_form,
    route           administration_route,
    release_type    release_type,
    status          form_mapping_status  NOT NULL DEFAULT 'proposed',
    version         integer              NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by      uuid                 NOT NULL REFERENCES users (id),
    created_at      timestamptz          NOT NULL DEFAULT now(),
    approved_by     uuid                 REFERENCES users (id),
    approved_at     timestamptz,
    retired_by      uuid                 REFERENCES users (id),
    retired_at      timestamptz,
    UNIQUE (organization_id, id),
    -- Medicines need all three; nothing else has any.
    CONSTRAINT import_form_mappings_medicine_fields CHECK (
        CASE WHEN outcome = 'medicine'
             THEN dosage_form IS NOT NULL AND route IS NOT NULL AND release_type IS NOT NULL
             ELSE dosage_form IS NULL AND route IS NULL AND release_type IS NULL END),
    -- Four eyes: the proposer never approves.
    CONSTRAINT import_form_mappings_four_eyes CHECK (approved_by IS DISTINCT FROM created_by),
    CONSTRAINT import_form_mappings_approval CHECK (
        (approved_by IS NULL) = (approved_at IS NULL)
        AND (status <> 'approved' OR approved_by IS NOT NULL)
        AND (status = 'retired') = (retired_by IS NOT NULL AND retired_at IS NOT NULL))
);

-- One live meaning per wording; a retired one may be replaced.
CREATE UNIQUE INDEX import_form_mappings_one_live
    ON import_form_mappings (organization_id, wording_key) WHERE status <> 'retired';

-- What a mapping says is fixed: a different meaning is a new mapping, reviewed again.
-- Status moves proposed → approved → retired, or proposed → retired.
CREATE FUNCTION guard_import_form_mapping() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'form mappings are kept'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'import_form_mappings_kept';
    END IF;
    IF (NEW.organization_id, NEW.wording_key, NEW.wording, NEW.outcome, NEW.dosage_form,
            NEW.route, NEW.release_type, NEW.created_by, NEW.created_at)
            IS DISTINCT FROM (OLD.organization_id, OLD.wording_key, OLD.wording, OLD.outcome,
            OLD.dosage_form, OLD.route, OLD.release_type, OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'a form mapping''s meaning is fixed'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'import_form_mappings_fixed';
    END IF;
    IF NEW.status IS DISTINCT FROM OLD.status AND NOT (
            (OLD.status = 'proposed' AND NEW.status IN ('approved', 'retired'))
            OR (OLD.status = 'approved' AND NEW.status = 'retired')) THEN
        RAISE EXCEPTION 'form mapping cannot go from % to %', OLD.status, NEW.status
            USING ERRCODE = 'check_violation', CONSTRAINT = 'import_form_mappings_transition';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER import_form_mappings_guard BEFORE UPDATE OR DELETE ON import_form_mappings
    FOR EACH ROW EXECUTE FUNCTION guard_import_form_mapping();

-- Counts from the latest parse: candidates, rows in review per reason, unmapped wordings.
ALTER TABLE import_runs ADD COLUMN parse_summary jsonb
    CHECK (parse_summary IS NULL OR jsonb_typeof(parse_summary) = 'object');

-- The latest parse of each row. Parsing again (after more mappings are approved) replaces
-- these, until drafts are made from the run.
CREATE TABLE import_row_results (
    organization_id uuid    NOT NULL,
    run_id          uuid    NOT NULL,
    row_number      integer NOT NULL,
    candidate       jsonb   CHECK (candidate IS NULL OR jsonb_typeof(candidate) = 'object'),
    reasons         text[]  NOT NULL,
    PRIMARY KEY (run_id, row_number),
    FOREIGN KEY (run_id, row_number) REFERENCES import_rows (run_id, row_number),
    FOREIGN KEY (organization_id, run_id) REFERENCES import_runs (organization_id, id),
    -- A row is either a candidate or in review, with at least one reason.
    CONSTRAINT import_row_results_one_outcome CHECK ((candidate IS NULL) = (cardinality(reasons) > 0))
);

CREATE INDEX import_row_results_reasons ON import_row_results USING gin (reasons);

-- Once drafts were made from a run, its results are what the drafts came from.
CREATE FUNCTION guard_import_row_results() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    run uuid := CASE WHEN TG_OP = 'DELETE' THEN OLD.run_id ELSE NEW.run_id END;
BEGIN
    IF EXISTS (SELECT 1 FROM import_runs WHERE id = run AND status = 'drafted') THEN
        RAISE EXCEPTION 'drafts were made from this run; its results are fixed'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'import_row_results_drafted';
    END IF;
    RETURN CASE WHEN TG_OP = 'DELETE' THEN OLD ELSE NEW END;
END;
$$;

CREATE TRIGGER import_row_results_guard BEFORE INSERT OR UPDATE OR DELETE ON import_row_results
    FOR EACH ROW EXECUTE FUNCTION guard_import_row_results();
