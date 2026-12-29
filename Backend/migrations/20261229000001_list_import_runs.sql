-- Importing the lists Medina fills in (plan `four_imports_plan`): suppliers first, employees
-- next. One table of runs for both, working as `customer_import_runs` does.
--
-- A file is checked first: the run keeps its rows as read and what each came to (ok, possible
-- duplicate, already in Medina, error). Applying a run creates the ok rows, and the duplicate
-- rows the person confirmed, in one transaction. A record already in Medina is never changed.
-- A file applies once per kind: a second run of the same bytes is refused.

CREATE TABLE list_import_runs (
    id              uuid                   PRIMARY KEY,
    organization_id uuid                   NOT NULL REFERENCES organizations (id),
    -- What the file lists. Each new kind is added here by its own migration.
    kind            text                   NOT NULL CHECK (kind IN ('suppliers')),
    file_name       text                   NOT NULL CHECK (length(btrim(file_name)) BETWEEN 1 AND 255),
    file_sha256     text                   NOT NULL CHECK (file_sha256 ~ '^[0-9a-f]{64}$'),
    sheet           text,
    status          customer_import_status NOT NULL DEFAULT 'checked',
    -- The file's columns and the field each was read as.
    columns         jsonb                  NOT NULL,
    -- Every data row: its number, the values read and what it came to.
    rows            jsonb                  NOT NULL,
    total_rows      integer                NOT NULL CHECK (total_rows >= 0),
    ok_rows         integer                NOT NULL CHECK (ok_rows >= 0),
    duplicate_rows  integer                NOT NULL CHECK (duplicate_rows >= 0),
    existing_rows   integer                NOT NULL CHECK (existing_rows >= 0),
    error_rows      integer                NOT NULL CHECK (error_rows >= 0),
    created_rows    integer                CHECK (created_rows IS NULL OR created_rows >= 0),
    skipped_rows    integer                CHECK (skipped_rows IS NULL OR skipped_rows >= 0),
    checked_by      uuid                   NOT NULL REFERENCES users (id),
    checked_at      timestamptz            NOT NULL DEFAULT now(),
    applied_by      uuid                   REFERENCES users (id),
    applied_at      timestamptz,
    UNIQUE (organization_id, id),
    CONSTRAINT list_import_runs_applied CHECK (
        (status = 'applied')
        = (applied_by IS NOT NULL AND applied_at IS NOT NULL
           AND created_rows IS NOT NULL AND skipped_rows IS NOT NULL))
);

-- The same file is applied once.
CREATE UNIQUE INDEX list_import_runs_file_once
    ON list_import_runs (organization_id, kind, file_sha256) WHERE status = 'applied';
CREATE INDEX list_import_runs_recent_idx
    ON list_import_runs (organization_id, kind, id DESC);

-- A checked run is applied once; an applied run never changes.
CREATE FUNCTION guard_list_import_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'applied' THEN
        RAISE EXCEPTION 'an applied list import never changes'
            USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.kind, NEW.file_name, NEW.file_sha256, NEW.checked_by,
        NEW.checked_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.kind, OLD.file_name, OLD.file_sha256, OLD.checked_by,
        OLD.checked_at) THEN
        RAISE EXCEPTION 'a list import''s kind, file and checker never change'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER list_import_runs_guard BEFORE UPDATE ON list_import_runs
    FOR EACH ROW EXECUTE FUNCTION guard_list_import_run();
CREATE TRIGGER list_import_runs_no_delete BEFORE DELETE ON list_import_runs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER list_import_runs_no_truncate BEFORE TRUNCATE ON list_import_runs
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- The import that created a supplier, if one did.
ALTER TABLE suppliers
    ADD COLUMN import_run_id uuid,
    ADD CONSTRAINT suppliers_import_run_fk
        FOREIGN KEY (organization_id, import_run_id)
        REFERENCES list_import_runs (organization_id, id);
