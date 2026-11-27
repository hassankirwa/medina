-- Increment 2d.R2: staging for imported files (ADR 0011, PRD §14).
--
-- A file is staged once per organization and kind: its SHA-256 identifies it, so staging
-- the same file again returns the existing run and adds no rows. Every raw row is kept
-- exactly as read, in order, and is never changed: parsing (2d.R3) and drafts (2d.R4) refer
-- to it as evidence. Nothing here touches the catalogue or stock.

CREATE TYPE import_kind AS ENUM ('catalogue_list');

-- Forward only: staged → parsed → drafted. Later steps add their own values.
CREATE TYPE import_run_status AS ENUM ('staged', 'parsed', 'drafted');

CREATE TABLE import_runs (
    id              uuid              PRIMARY KEY,
    organization_id uuid              NOT NULL REFERENCES organizations (id),
    kind            import_kind       NOT NULL,
    -- Name as uploaded, without any directory part.
    file_name       text              NOT NULL CHECK (length(file_name) BETWEEN 1 AND 255
                                                      AND file_name !~ '[/\\]'),
    sha256          text              NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    size_bytes      bigint            NOT NULL CHECK (size_bytes > 0),
    -- Column names from the file's first row, as read.
    header          jsonb             NOT NULL CHECK (jsonb_typeof(header) = 'array'
                                                      AND jsonb_array_length(header) > 0),
    row_count       integer           NOT NULL CHECK (row_count >= 0),
    status          import_run_status NOT NULL DEFAULT 'staged',
    version         integer           NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by      uuid              NOT NULL REFERENCES users (id),
    created_at      timestamptz       NOT NULL DEFAULT now(),
    updated_at      timestamptz       NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, kind, sha256)
);

CREATE TABLE import_rows (
    organization_id uuid    NOT NULL,
    run_id          uuid    NOT NULL,
    -- 1 is the first record after the header.
    row_number      integer NOT NULL CHECK (row_number >= 1),
    -- File line the record starts on, so a reviewer can find it (quoted cells may span lines).
    line            integer NOT NULL CHECK (line >= 2),
    raw_cells       jsonb   NOT NULL CHECK (jsonb_typeof(raw_cells) = 'array'),
    PRIMARY KEY (run_id, row_number),
    FOREIGN KEY (organization_id, run_id) REFERENCES import_runs (organization_id, id)
);

-- Raw rows are evidence: written once with their run, never changed or removed.
CREATE FUNCTION guard_import_rows() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'import rows are append-only'
        USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'import_rows_append_only';
END;
$$;

CREATE TRIGGER import_rows_append_only BEFORE UPDATE OR DELETE ON import_rows
    FOR EACH ROW EXECUTE FUNCTION guard_import_rows();

-- A run's file is fixed; only its status (forward) and bookkeeping change.
CREATE FUNCTION guard_import_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'import runs are kept'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'import_runs_kept';
    END IF;
    IF (NEW.organization_id, NEW.kind, NEW.file_name, NEW.sha256, NEW.size_bytes, NEW.header,
            NEW.row_count, NEW.created_by, NEW.created_at)
            IS DISTINCT FROM (OLD.organization_id, OLD.kind, OLD.file_name, OLD.sha256,
            OLD.size_bytes, OLD.header, OLD.row_count, OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'an import run''s file is fixed'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'import_runs_file_fixed';
    END IF;
    IF NEW.status < OLD.status THEN
        RAISE EXCEPTION 'import run status moves forward only'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'import_runs_forward';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER import_runs_guard BEFORE UPDATE OR DELETE ON import_runs
    FOR EACH ROW EXECUTE FUNCTION guard_import_run();

-- New permission (must match medina_domain::identity::Permission). Stewards stage files;
-- approving and committing imports keep their existing permissions.
INSERT INTO permissions (code, scope, description) VALUES
    ('imports.stage', 'organization', 'Upload, stage and review import files');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('catalogue_steward', 'imports.stage');
