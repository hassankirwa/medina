-- Opening invoices (plan `finance` phase 5.1; BD-55; ADR 0015).
--
-- Each invoice still open in the old system is brought in from a file, so customers' statements
-- and ageing are right from the first day. Finance checks a file (every row read and checked,
-- the check kept); the director approves it, never the checker; finance applies it, never the
-- approver. Applying posts one entry per invoice, dated the invoice's date: Receivables debited
-- for the customer (with the due date), Opening balances credited. A file is applied once, and
-- an old invoice number is imported once. Nothing is deleted.

CREATE TYPE opening_import_status AS ENUM ('checked', 'approved', 'applied', 'rejected');

CREATE TABLE opening_invoice_imports (
    id               uuid                  PRIMARY KEY,
    organization_id  uuid                  NOT NULL REFERENCES organizations (id),
    file_name        text                  NOT NULL CHECK (length(btrim(file_name)) BETWEEN 1 AND 255),
    file_sha256      text                  NOT NULL CHECK (file_sha256 ~ '^[0-9a-f]{64}$'),
    sheet            text,
    status           opening_import_status NOT NULL DEFAULT 'checked',
    -- The file's columns and every row as read and checked (values, errors, checked figures).
    columns          jsonb                 NOT NULL,
    rows             jsonb                 NOT NULL,
    total_rows       integer               NOT NULL CHECK (total_rows >= 0),
    ok_rows          integer               NOT NULL CHECK (ok_rows >= 0),
    error_rows       integer               NOT NULL CHECK (error_rows >= 0),
    -- What the ok rows add up to.
    total            numeric               NOT NULL CHECK (total >= 0 AND scale(total) <= 2 AND total < 1e12),
    checked_by       uuid                  NOT NULL REFERENCES users (id),
    checked_at       timestamptz           NOT NULL DEFAULT now(),
    approved_by      uuid                  REFERENCES users (id),
    approved_at      timestamptz,
    -- The approver's comment, or why the file was sent back (required then).
    decision_comment text                  CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    rejected_by      uuid                  REFERENCES users (id),
    rejected_at      timestamptz,
    applied_by       uuid                  REFERENCES users (id),
    applied_at       timestamptz,
    applied_rows     integer               CHECK (applied_rows IS NULL OR applied_rows >= 0),
    version          integer               NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    CONSTRAINT opening_imports_approved CHECK (
        (status IN ('approved', 'applied')) = (approved_by IS NOT NULL AND approved_at IS NOT NULL)),
    CONSTRAINT opening_imports_rejected CHECK (
        (status = 'rejected') = (rejected_by IS NOT NULL AND rejected_at IS NOT NULL AND decision_comment IS NOT NULL)),
    CONSTRAINT opening_imports_applied CHECK (
        (status = 'applied') = (applied_by IS NOT NULL AND applied_at IS NOT NULL AND applied_rows IS NOT NULL)),
    -- Four eyes: the approver did not check the file and does not apply it.
    CONSTRAINT opening_imports_four_eyes CHECK (
        approved_by IS NULL OR (approved_by <> checked_by AND approved_by IS DISTINCT FROM applied_by)),
    CONSTRAINT opening_imports_reject_four_eyes CHECK (rejected_by IS NULL OR rejected_by <> checked_by)
);

-- The same file is applied once.
CREATE UNIQUE INDEX opening_imports_file_once
    ON opening_invoice_imports (organization_id, file_sha256) WHERE status = 'applied';
CREATE INDEX opening_imports_recent_idx ON opening_invoice_imports (organization_id, id DESC);

CREATE FUNCTION guard_opening_import() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status IN ('applied', 'rejected') THEN
        RAISE EXCEPTION 'an applied or sent back opening invoice file never changes'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'opening_imports_fixed';
    END IF;
    IF (NEW.organization_id, NEW.file_name, NEW.file_sha256, NEW.sheet, NEW.columns, NEW.rows,
        NEW.total_rows, NEW.ok_rows, NEW.error_rows, NEW.total, NEW.checked_by, NEW.checked_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.file_name, OLD.file_sha256, OLD.sheet, OLD.columns, OLD.rows,
        OLD.total_rows, OLD.ok_rows, OLD.error_rows, OLD.total, OLD.checked_by, OLD.checked_at) THEN
        RAISE EXCEPTION 'an opening invoice file''s rows and checker never change'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'opening_imports_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER opening_imports_fixed BEFORE UPDATE ON opening_invoice_imports
    FOR EACH ROW EXECUTE FUNCTION guard_opening_import();
CREATE TRIGGER opening_imports_no_delete BEFORE DELETE ON opening_invoice_imports
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER opening_imports_no_truncate BEFORE TRUNCATE ON opening_invoice_imports
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- One invoice brought in: the source of its entry. Append-only.
CREATE TABLE opening_invoices (
    id              uuid    PRIMARY KEY,
    organization_id uuid    NOT NULL,
    import_id       uuid    NOT NULL,
    -- The file's row it came from.
    row_no          integer NOT NULL CHECK (row_no > 0),
    customer_id     uuid    NOT NULL,
    branch_id       uuid    NOT NULL,
    -- The old system's invoice number, as printed on the invoice the customer holds.
    invoice_number  text    NOT NULL CHECK (length(btrim(invoice_number)) BETWEEN 1 AND 50),
    invoice_date    date    NOT NULL,
    due_date        date    NOT NULL CHECK (due_date >= invoice_date),
    -- What the customer still owed on it in the old system.
    amount          numeric NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    entry_id        uuid    NOT NULL,
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, import_id) REFERENCES opening_invoice_imports (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, entry_id) REFERENCES finance_entries (organization_id, id)
);

-- An old invoice number is brought in once (case and spaces ignored).
CREATE UNIQUE INDEX opening_invoices_number_once
    ON opening_invoices (organization_id, upper(btrim(invoice_number)));
CREATE INDEX opening_invoices_customer_idx ON opening_invoices (organization_id, customer_id);

CREATE TRIGGER opening_invoices_no_update BEFORE UPDATE ON opening_invoices
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER opening_invoices_no_delete BEFORE DELETE ON opening_invoices
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER opening_invoices_no_truncate BEFORE TRUNCATE ON opening_invoices
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
