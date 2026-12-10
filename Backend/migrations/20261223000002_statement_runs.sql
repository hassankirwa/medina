-- Finance gaps G2: statement runs (design F9r). Finance picks customers (home branch, with a
-- balance or overdue only, an as-of date and the period's start), and the run keeps one row
-- per customer with what they owed when it was made. Each statement is opened, printed, or
-- sent by the email or WhatsApp links to the accounts contact; "sent" is marked by hand (no
-- email service yet: real sending waits for a provider). Runs and rows are never deleted;
-- a row's sent mark is set once.

CREATE TABLE statement_runs (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    number          integer     NOT NULL CHECK (number > 0),
    branch_id       uuid,
    overdue_only    boolean     NOT NULL,
    period_from     date        NOT NULL,
    as_of           date        NOT NULL CHECK (as_of >= period_from AND as_of - period_from <= 366),
    created_by      uuid        NOT NULL REFERENCES users (id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, number),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id)
);

CREATE TABLE statement_run_customers (
    organization_id uuid        NOT NULL,
    run_id          uuid        NOT NULL,
    customer_id     uuid        NOT NULL,
    position        integer     NOT NULL CHECK (position > 0),
    -- What the customer owed (invoices less unmatched payments) and what of it was past due,
    -- when the run was made.
    balance         numeric     NOT NULL CHECK (scale(balance) <= 2),
    overdue         numeric     NOT NULL CHECK (overdue >= 0 AND scale(overdue) <= 2),
    sent_at         timestamptz,
    sent_by         uuid        REFERENCES users (id),
    sent_via        text        CHECK (sent_via IN ('email', 'whatsapp', 'print', 'other')),
    PRIMARY KEY (organization_id, run_id, customer_id),
    UNIQUE (organization_id, run_id, position),
    FOREIGN KEY (organization_id, run_id) REFERENCES statement_runs (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    CONSTRAINT statement_run_customers_sent CHECK (
        (sent_at IS NULL) = (sent_by IS NULL) AND (sent_at IS NULL) = (sent_via IS NULL))
);

CREATE TRIGGER statement_runs_no_delete BEFORE DELETE ON statement_runs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER statement_runs_no_update BEFORE UPDATE ON statement_runs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER statement_run_customers_no_delete BEFORE DELETE ON statement_run_customers
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- Only the sent mark changes, once.
CREATE FUNCTION statement_run_customers_guard() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.sent_at IS NOT NULL
       OR (NEW.organization_id, NEW.run_id, NEW.customer_id, NEW.position, NEW.balance, NEW.overdue)
          IS DISTINCT FROM
          (OLD.organization_id, OLD.run_id, OLD.customer_id, OLD.position, OLD.balance, OLD.overdue) THEN
        RAISE EXCEPTION 'a statement run row only gains its sent mark, once'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER statement_run_customers_guard BEFORE UPDATE ON statement_run_customers
    FOR EACH ROW EXECUTE FUNCTION statement_run_customers_guard();
