-- Sales module, slice 1, phase 2 (plan `sales-customers`; BD-48, BD-51): customer credit.
--
-- A credit limit changes only through a request (CLR-00001) that finance raises with a reason
-- and a second person approves (director, super administrator), never the requester. The
-- customer row keeps the limit in force and the approved request that set it; a customer
-- without one buys for cash only. One request per customer is open at a time.
--
-- Until Medina keeps invoices and payments (`docs/finance_later.md`), finance records each
-- customer's balance from the current system, split by age, by hand or by a file upload; the
-- latest (by its date, then when it was recorded) is the one in force. Balances are never
-- changed: a correction is a newer record.

INSERT INTO permissions (code, scope, description) VALUES
    ('customers.credit.manage', 'organization',
     'Request customer credit limit changes, record customer balances and upload balance files'),
    ('customers.credit.approve', 'organization',
     'Approve or reject customer credit limit changes (never one you requested)');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('finance_officer', 'customers.credit.manage'),
    ('director',        'customers.credit.approve')
ON CONFLICT DO NOTHING;

CREATE TYPE credit_limit_request_status AS ENUM ('submitted', 'approved', 'rejected', 'withdrawn');

CREATE TABLE credit_limit_request_numbers (
    organization_id uuid    PRIMARY KEY REFERENCES organizations (id),
    last_number     integer NOT NULL CHECK (last_number > 0)
);

CREATE TABLE credit_limit_requests (
    id               uuid                        PRIMARY KEY,
    organization_id  uuid                        NOT NULL REFERENCES organizations (id),
    number           integer                     NOT NULL CHECK (number > 0),
    customer_id      uuid                        NOT NULL,
    -- The limit in force when the request was made (null: none).
    current_limit    numeric(14,2)               CHECK (current_limit IS NULL OR current_limit >= 0),
    requested_limit  numeric(14,2)               NOT NULL CHECK (requested_limit >= 0),
    reason           text                        NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 1000),
    status           credit_limit_request_status NOT NULL DEFAULT 'submitted',
    -- The customer import whose file gave this opening limit, if one did.
    import_run_id    uuid,
    requested_by     uuid                        NOT NULL REFERENCES users (id),
    requested_at     timestamptz                 NOT NULL DEFAULT now(),
    decided_by       uuid                        REFERENCES users (id),
    decided_at       timestamptz,
    decision_comment text                        CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    version          integer                     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, import_run_id) REFERENCES customer_import_runs (organization_id, id),
    CONSTRAINT credit_limit_requests_decided CHECK (
        (status = 'submitted') = (decided_by IS NULL AND decided_at IS NULL)),
    CONSTRAINT credit_limit_requests_rejection_comment CHECK (
        status <> 'rejected' OR decision_comment IS NOT NULL),
    -- Four eyes: the requester never approves or rejects; only they withdraw.
    CONSTRAINT credit_limit_requests_four_eyes CHECK (
        status NOT IN ('approved', 'rejected') OR decided_by <> requested_by),
    CONSTRAINT credit_limit_requests_withdrawn_by_requester CHECK (
        status <> 'withdrawn' OR decided_by = requested_by)
);

-- One open request per customer.
CREATE UNIQUE INDEX credit_limit_requests_one_open
    ON credit_limit_requests (customer_id) WHERE status = 'submitted';
CREATE INDEX credit_limit_requests_status_idx
    ON credit_limit_requests (organization_id, status, number DESC);
CREATE INDEX credit_limit_requests_customer_idx
    ON credit_limit_requests (organization_id, customer_id, number DESC);

-- A request is decided once; what was asked never changes.
CREATE FUNCTION guard_credit_limit_request() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status <> 'submitted' THEN
        RAISE EXCEPTION 'a decided credit limit request never changes'
            USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.number, NEW.customer_id, NEW.current_limit, NEW.requested_limit,
        NEW.reason, NEW.import_run_id, NEW.requested_by, NEW.requested_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.number, OLD.customer_id, OLD.current_limit, OLD.requested_limit,
        OLD.reason, OLD.import_run_id, OLD.requested_by, OLD.requested_at) THEN
        RAISE EXCEPTION 'what a credit limit request asks never changes'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER credit_limit_requests_guard BEFORE UPDATE ON credit_limit_requests
    FOR EACH ROW EXECUTE FUNCTION guard_credit_limit_request();
CREATE TRIGGER credit_limit_requests_no_delete BEFORE DELETE ON credit_limit_requests
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER credit_limit_requests_no_truncate BEFORE TRUNCATE ON credit_limit_requests
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- The limit in force and the approved request that set it.
ALTER TABLE customers
    ADD COLUMN credit_limit numeric(14,2) CHECK (credit_limit IS NULL OR credit_limit >= 0),
    ADD COLUMN credit_limit_request_id uuid,
    ADD CONSTRAINT customers_credit_limit_request_fk
        FOREIGN KEY (organization_id, credit_limit_request_id)
        REFERENCES credit_limit_requests (organization_id, id),
    ADD CONSTRAINT customers_credit_limit_approved CHECK (
        (credit_limit IS NULL) = (credit_limit_request_id IS NULL));

-- A limit is set only by the approved request that names it.
CREATE FUNCTION guard_customer_credit_limit() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    approved numeric(14,2);
BEGIN
    IF (NEW.credit_limit, NEW.credit_limit_request_id)
       IS NOT DISTINCT FROM (OLD.credit_limit, OLD.credit_limit_request_id) THEN
        RETURN NEW;
    END IF;
    SELECT requested_limit INTO approved FROM credit_limit_requests
    WHERE id = NEW.credit_limit_request_id AND customer_id = NEW.id AND status = 'approved';
    IF approved IS NULL OR approved <> NEW.credit_limit THEN
        RAISE EXCEPTION 'a credit limit is set only by an approved limit request'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER customers_credit_limit_guard BEFORE UPDATE OF credit_limit, credit_limit_request_id
    ON customers FOR EACH ROW EXECUTE FUNCTION guard_customer_credit_limit();

-- Balance files: checked, then applied once.
CREATE TYPE balance_upload_status AS ENUM ('checked', 'applied');

CREATE TABLE balance_upload_runs (
    id              uuid                  PRIMARY KEY,
    organization_id uuid                  NOT NULL REFERENCES organizations (id),
    file_name       text                  NOT NULL CHECK (length(btrim(file_name)) BETWEEN 1 AND 255),
    file_sha256     text                  NOT NULL CHECK (file_sha256 ~ '^[0-9a-f]{64}$'),
    sheet           text,
    status          balance_upload_status NOT NULL DEFAULT 'checked',
    columns         jsonb                 NOT NULL,
    rows            jsonb                 NOT NULL,
    total_rows      integer               NOT NULL CHECK (total_rows >= 0),
    ok_rows         integer               NOT NULL CHECK (ok_rows >= 0),
    error_rows      integer               NOT NULL CHECK (error_rows >= 0),
    applied_rows    integer               CHECK (applied_rows IS NULL OR applied_rows >= 0),
    checked_by      uuid                  NOT NULL REFERENCES users (id),
    checked_at      timestamptz           NOT NULL DEFAULT now(),
    applied_by      uuid                  REFERENCES users (id),
    applied_at      timestamptz,
    UNIQUE (organization_id, id),
    CONSTRAINT balance_upload_runs_applied CHECK (
        (status = 'applied')
        = (applied_by IS NOT NULL AND applied_at IS NOT NULL AND applied_rows IS NOT NULL))
);

CREATE UNIQUE INDEX balance_upload_runs_file_once
    ON balance_upload_runs (organization_id, file_sha256) WHERE status = 'applied';
CREATE INDEX balance_upload_runs_recent_idx
    ON balance_upload_runs (organization_id, id DESC);

CREATE FUNCTION guard_balance_upload_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'applied' THEN
        RAISE EXCEPTION 'an applied balance upload never changes'
            USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.file_name, NEW.file_sha256, NEW.checked_by, NEW.checked_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.file_name, OLD.file_sha256, OLD.checked_by, OLD.checked_at) THEN
        RAISE EXCEPTION 'a balance upload''s file and checker never change'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER balance_upload_runs_guard BEFORE UPDATE ON balance_upload_runs
    FOR EACH ROW EXECUTE FUNCTION guard_balance_upload_run();
CREATE TRIGGER balance_upload_runs_no_delete BEFORE DELETE ON balance_upload_runs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER balance_upload_runs_no_truncate BEFORE TRUNCATE ON balance_upload_runs
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

CREATE TYPE customer_balance_source AS ENUM ('manual', 'upload');

-- A customer's balance on a date, split by age. Append-only.
CREATE TABLE customer_balances (
    id              uuid                    PRIMARY KEY,
    organization_id uuid                    NOT NULL,
    customer_id     uuid                    NOT NULL,
    as_of           date                    NOT NULL,
    balance         numeric(14,2)           NOT NULL,
    not_due         numeric(14,2)           NOT NULL,
    days_1_30       numeric(14,2)           NOT NULL CHECK (days_1_30 >= 0),
    days_31_60      numeric(14,2)           NOT NULL CHECK (days_31_60 >= 0),
    days_61_90      numeric(14,2)           NOT NULL CHECK (days_61_90 >= 0),
    days_90_plus    numeric(14,2)           NOT NULL CHECK (days_90_plus >= 0),
    source          customer_balance_source NOT NULL,
    upload_run_id   uuid,
    note            text                    CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 500),
    recorded_by     uuid                    NOT NULL REFERENCES users (id),
    recorded_at     timestamptz             NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, upload_run_id) REFERENCES balance_upload_runs (organization_id, id),
    CONSTRAINT customer_balances_bands_sum CHECK (
        balance = not_due + days_1_30 + days_31_60 + days_61_90 + days_90_plus),
    CONSTRAINT customer_balances_source CHECK ((source = 'upload') = (upload_run_id IS NOT NULL))
);

CREATE INDEX customer_balances_latest_idx
    ON customer_balances (customer_id, as_of DESC, recorded_at DESC, id DESC);

CREATE TRIGGER customer_balances_no_update BEFORE UPDATE ON customer_balances
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER customer_balances_no_delete BEFORE DELETE ON customer_balances
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER customer_balances_no_truncate BEFORE TRUNCATE ON customer_balances
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
