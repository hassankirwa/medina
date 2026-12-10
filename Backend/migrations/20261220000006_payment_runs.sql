-- Supplier payment runs (plan `finance` phase 4.3; designs P3, P3p; ADR 0015).
--
-- Finance proposes a run: posted bills still owed, due by a date, paid from one bank or M-Pesa
-- journal on a pay date. The run is numbered PR-<year>-<number> when proposed (gapless per year
-- of the pay date; a run sent back or cancelled keeps its number). The director approves it,
-- never the proposer. Marking it paid posts one payment entry per supplier, matched to each of
-- its bills for the amount the run pays. Nothing is deleted; a run that is paid, sent back or
-- cancelled never changes, and its bills can go on another run.

CREATE TYPE payment_run_status AS ENUM ('awaiting_approval', 'approved', 'paid', 'rejected', 'cancelled');

CREATE TABLE payment_runs (
    id               uuid               PRIMARY KEY,
    organization_id  uuid               NOT NULL REFERENCES organizations (id),
    year             smallint           NOT NULL,
    number           bigint             NOT NULL CHECK (number > 0),
    -- The bank or M-Pesa journal paying; its default account is credited.
    journal_id       uuid               NOT NULL,
    pay_date         date               NOT NULL,
    -- Bills due on or before this date were proposed.
    due_by           date               NOT NULL,
    note             text               CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 1000),
    status           payment_run_status NOT NULL DEFAULT 'awaiting_approval',
    total            numeric            NOT NULL CHECK (total > 0 AND scale(total) <= 2 AND total < 1e12),
    proposed_by      uuid               NOT NULL REFERENCES users (id),
    proposed_at      timestamptz        NOT NULL DEFAULT now(),
    approved_by      uuid               REFERENCES users (id),
    approved_at      timestamptz,
    -- The approver's comment, or why the run was sent back.
    decision_comment text               CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    paid_by          uuid               REFERENCES users (id),
    paid_at          timestamptz,
    cancelled_by     uuid               REFERENCES users (id),
    cancelled_at     timestamptz,
    cancel_reason    text               CHECK (cancel_reason IS NULL OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    version          integer            NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    CONSTRAINT payment_runs_number UNIQUE (organization_id, year, number),
    CONSTRAINT payment_runs_year CHECK (year = extract(year FROM pay_date)),
    FOREIGN KEY (organization_id, journal_id) REFERENCES finance_journals (organization_id, id),
    CONSTRAINT payment_runs_approved CHECK (
        (status IN ('approved', 'paid')) = (approved_by IS NOT NULL AND approved_at IS NOT NULL)),
    CONSTRAINT payment_runs_paid CHECK (
        (status = 'paid') = (paid_by IS NOT NULL AND paid_at IS NOT NULL)),
    CONSTRAINT payment_runs_rejected CHECK (status <> 'rejected' OR decision_comment IS NOT NULL),
    CONSTRAINT payment_runs_cancelled CHECK (
        (status = 'cancelled') = (cancelled_by IS NOT NULL AND cancelled_at IS NOT NULL AND cancel_reason IS NOT NULL)),
    -- Four eyes: the approver is not the proposer; whoever approved does not mark it paid.
    CONSTRAINT payment_runs_four_eyes CHECK (
        approved_by IS NULL OR (approved_by <> proposed_by AND approved_by IS DISTINCT FROM paid_by))
);
CREATE INDEX payment_runs_list_idx ON payment_runs (organization_id, proposed_at DESC, id DESC);

-- One row per supplier paid by a run: the source of that supplier's payment entry.
CREATE TABLE payment_run_suppliers (
    id              uuid    PRIMARY KEY,
    organization_id uuid    NOT NULL,
    run_id          uuid    NOT NULL,
    supplier_id     uuid    NOT NULL,
    amount          numeric NOT NULL CHECK (amount > 0 AND scale(amount) <= 2),
    -- Set when the run is marked paid: the payment entry, and the bank's or M-Pesa's reference
    -- for the transfer if finance typed one.
    entry_id        uuid,
    reference       text    CHECK (reference IS NULL OR length(btrim(reference)) BETWEEN 1 AND 100),
    UNIQUE (run_id, supplier_id),
    FOREIGN KEY (organization_id, run_id) REFERENCES payment_runs (organization_id, id),
    FOREIGN KEY (organization_id, supplier_id) REFERENCES suppliers (organization_id, id),
    FOREIGN KEY (organization_id, entry_id) REFERENCES finance_entries (organization_id, id)
);

-- The bills a run pays, each for its balance due when proposed.
CREATE TABLE payment_run_bills (
    run_id          uuid    NOT NULL,
    bill_id         uuid    NOT NULL,
    organization_id uuid    NOT NULL,
    supplier_id     uuid    NOT NULL,
    -- The bill's payables line (the open item the payment settles).
    line_id         uuid    NOT NULL,
    amount          numeric NOT NULL CHECK (amount > 0 AND scale(amount) <= 2),
    -- Set when the run is paid, sent back or cancelled: the bill can go on another run.
    released        boolean NOT NULL DEFAULT false,
    PRIMARY KEY (run_id, bill_id),
    FOREIGN KEY (organization_id, run_id) REFERENCES payment_runs (organization_id, id),
    FOREIGN KEY (organization_id, bill_id) REFERENCES supplier_bills (organization_id, id),
    FOREIGN KEY (run_id, supplier_id) REFERENCES payment_run_suppliers (run_id, supplier_id),
    FOREIGN KEY (organization_id, line_id) REFERENCES finance_lines (organization_id, id)
);
-- A bill is on one open run at most.
CREATE UNIQUE INDEX payment_run_bills_once ON payment_run_bills (bill_id) WHERE NOT released;

CREATE FUNCTION guard_payment_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status IN ('paid', 'rejected', 'cancelled') THEN
        RAISE EXCEPTION 'a paid, sent back or cancelled payment run never changes'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'payment_runs_fixed';
    END IF;
    IF NEW.organization_id IS DISTINCT FROM OLD.organization_id
       OR NEW.year IS DISTINCT FROM OLD.year OR NEW.number IS DISTINCT FROM OLD.number
       OR NEW.journal_id IS DISTINCT FROM OLD.journal_id OR NEW.pay_date IS DISTINCT FROM OLD.pay_date
       OR NEW.total IS DISTINCT FROM OLD.total OR NEW.proposed_by IS DISTINCT FROM OLD.proposed_by THEN
        RAISE EXCEPTION 'a payment run''s number, journal, date, total and proposer never change'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'payment_runs_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER payment_runs_fixed BEFORE UPDATE ON payment_runs
    FOR EACH ROW EXECUTE FUNCTION guard_payment_run();
CREATE TRIGGER payment_runs_no_delete BEFORE DELETE ON payment_runs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- A supplier row only gains its entry (and reference), once; a bill row is only released, once.
CREATE FUNCTION guard_payment_run_part() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'payment run rows are never deleted'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'payment_runs_fixed';
    END IF;
    IF TG_TABLE_NAME = 'payment_run_suppliers' THEN
        IF OLD.entry_id IS NULL AND NEW.entry_id IS NOT NULL
           AND (NEW.id, NEW.organization_id, NEW.run_id, NEW.supplier_id, NEW.amount)
               IS NOT DISTINCT FROM (OLD.id, OLD.organization_id, OLD.run_id, OLD.supplier_id, OLD.amount) THEN
            RETURN NEW;
        END IF;
    ELSIF NOT OLD.released AND NEW.released
          AND (NEW.run_id, NEW.bill_id, NEW.organization_id, NEW.supplier_id, NEW.line_id, NEW.amount)
              IS NOT DISTINCT FROM (OLD.run_id, OLD.bill_id, OLD.organization_id, OLD.supplier_id, OLD.line_id, OLD.amount) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a payment run''s suppliers and bills never change'
        USING ERRCODE = 'check_violation', CONSTRAINT = 'payment_runs_fixed';
END $$;

CREATE TRIGGER payment_run_suppliers_fixed BEFORE UPDATE OR DELETE ON payment_run_suppliers
    FOR EACH ROW EXECUTE FUNCTION guard_payment_run_part();
CREATE TRIGGER payment_run_bills_fixed BEFORE UPDATE OR DELETE ON payment_run_bills
    FOR EACH ROW EXECUTE FUNCTION guard_payment_run_part();
