-- Sales module, slice 1, phase 1b (plan `sales-customers`): importing a customer list from the
-- system Medina is leaving.
--
-- A file is checked first: the run keeps its rows as read and what each came to (ok, possible
-- duplicate, already imported, error). Applying a run creates the ok rows, and the duplicate
-- rows the person confirmed as different customers, in one transaction. Rows with errors and
-- rows whose legacy code is already imported are never applied (updates are not imported).
-- A file applies once: a second run of the same bytes is refused. A credit limit in the file
-- is kept on the row only, for a limit request once credit control exists (plan phase 2).

CREATE TYPE customer_import_status AS ENUM ('checked', 'applied');

CREATE TABLE customer_import_runs (
    id              uuid                   PRIMARY KEY,
    organization_id uuid                   NOT NULL REFERENCES organizations (id),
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
    CONSTRAINT customer_import_runs_applied CHECK (
        (status = 'applied')
        = (applied_by IS NOT NULL AND applied_at IS NOT NULL
           AND created_rows IS NOT NULL AND skipped_rows IS NOT NULL))
);

-- The same file is applied once.
CREATE UNIQUE INDEX customer_import_runs_file_once
    ON customer_import_runs (organization_id, file_sha256) WHERE status = 'applied';
CREATE INDEX customer_import_runs_recent_idx
    ON customer_import_runs (organization_id, checked_at DESC, id DESC);

-- A checked run is applied once; an applied run never changes.
CREATE FUNCTION guard_customer_import_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'applied' THEN
        RAISE EXCEPTION 'an applied customer import never changes'
            USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.file_name, NEW.file_sha256, NEW.checked_by, NEW.checked_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.file_name, OLD.file_sha256, OLD.checked_by, OLD.checked_at) THEN
        RAISE EXCEPTION 'a customer import''s file and checker never change'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER customer_import_runs_guard BEFORE UPDATE ON customer_import_runs
    FOR EACH ROW EXECUTE FUNCTION guard_customer_import_run();
CREATE TRIGGER customer_import_runs_no_delete BEFORE DELETE ON customer_import_runs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER customer_import_runs_no_truncate BEFORE TRUNCATE ON customer_import_runs
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- The import that created a customer, if one did.
ALTER TABLE customers
    ADD COLUMN import_run_id uuid,
    ADD CONSTRAINT customers_import_run_fk
        FOREIGN KEY (organization_id, import_run_id)
        REFERENCES customer_import_runs (organization_id, id);
