-- Customer payments (plan `finance` phase 5.2; designs F5, F5s, F5c, F6; ADR 0015).
--
-- A payment from a customer is recorded with its method and reference and numbered
-- RCP-<year>-<n>. Recording posts one entry: the money account of the journal debited, VAT
-- withheld debited for a withholding certificate, Receivables credited for the customer with
-- both. The credit is matched to the customer's open invoices (the allocation); what is not
-- matched stays on account. Re-allocating undoes the matches and matches again; reversing
-- undoes them and posts the mirror entry, with a reason. Nothing is deleted.

CREATE TYPE customer_payment_method AS ENUM ('mpesa', 'bank_transfer', 'cash', 'cheque');

CREATE TABLE customer_payments (
    id                 uuid                    PRIMARY KEY,
    organization_id    uuid                    NOT NULL REFERENCES organizations (id),
    year               smallint                NOT NULL,
    number             bigint                  NOT NULL CHECK (number > 0),
    customer_id        uuid                    NOT NULL,
    -- Where the payment was received.
    branch_id          uuid                    NOT NULL,
    -- The M-Pesa, bank or cash journal; its default account is debited.
    journal_id         uuid                    NOT NULL,
    method             customer_payment_method NOT NULL,
    payment_date       date                    NOT NULL,
    -- The money received.
    amount             numeric                 NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    -- The M-Pesa code, the bank's reference or the cheque number.
    reference          text                    CHECK (reference IS NULL OR length(btrim(reference)) BETWEEN 1 AND 100),
    -- Who paid (a name or a phone number), as the customer gave it.
    paid_by            text                    CHECK (paid_by IS NULL OR length(btrim(paid_by)) BETWEEN 1 AND 200),
    cheque_bank        text                    CHECK (cheque_bank IS NULL OR length(btrim(cheque_bank)) BETWEEN 1 AND 100),
    cheque_date        date,
    -- A withholding VAT certificate given with the payment: it settles invoices like money.
    withholding_number text                    CHECK (withholding_number IS NULL OR length(btrim(withholding_number)) BETWEEN 1 AND 50),
    withholding_date   date,
    withholding_amount numeric                 CHECK (withholding_amount IS NULL OR (withholding_amount > 0 AND scale(withholding_amount) <= 2 AND withholding_amount < 1e12)),
    note               text                    CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 500),
    -- Recorded at a branch counter (`finance.counter`), allocated oldest first.
    at_counter         boolean                 NOT NULL,
    entry_id           uuid                    NOT NULL,
    recorded_by        uuid                    NOT NULL REFERENCES users (id),
    recorded_at        timestamptz             NOT NULL DEFAULT now(),
    reversed_by        uuid                    REFERENCES users (id),
    reversed_at        timestamptz,
    reverse_reason     text                    CHECK (reverse_reason IS NULL OR length(btrim(reverse_reason)) BETWEEN 1 AND 500),
    reversal_entry_id  uuid,
    version            integer                 NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, year, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, journal_id) REFERENCES finance_journals (organization_id, id),
    FOREIGN KEY (organization_id, entry_id) REFERENCES finance_entries (organization_id, id),
    FOREIGN KEY (organization_id, reversal_entry_id) REFERENCES finance_entries (organization_id, id),
    -- Cash has no reference; every other method has one.
    CONSTRAINT customer_payments_reference CHECK (method = 'cash' OR reference IS NOT NULL),
    CONSTRAINT customer_payments_cheque CHECK (
        method = 'cheque' OR (cheque_bank IS NULL AND cheque_date IS NULL)),
    CONSTRAINT customer_payments_withholding CHECK (
        (withholding_number IS NULL) = (withholding_amount IS NULL)
        AND (withholding_number IS NULL) = (withholding_date IS NULL)),
    CONSTRAINT customer_payments_reversed CHECK (
        (reversed_by IS NULL) = (reversed_at IS NULL)
        AND (reversed_at IS NULL) = (reverse_reason IS NULL)
        AND (reversed_at IS NULL) = (reversal_entry_id IS NULL))
);

-- Duplicate reference warnings look payments up by reference (case and spaces ignored).
CREATE INDEX customer_payments_reference_idx
    ON customer_payments (organization_id, upper(btrim(reference))) WHERE reference IS NOT NULL;
CREATE INDEX customer_payments_recent_idx
    ON customer_payments (organization_id, payment_date DESC, year DESC, number DESC);
CREATE INDEX customer_payments_customer_idx ON customer_payments (organization_id, customer_id);

-- Only a reversal changes a payment, once; allocation lives in the ledger's matches.
CREATE FUNCTION guard_customer_payment() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.reversed_at IS NOT NULL THEN
        RAISE EXCEPTION 'a reversed payment never changes'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'customer_payments_fixed';
    END IF;
    IF (NEW.organization_id, NEW.year, NEW.number, NEW.customer_id, NEW.branch_id, NEW.journal_id,
        NEW.method, NEW.payment_date, NEW.amount, NEW.reference, NEW.paid_by, NEW.cheque_bank,
        NEW.cheque_date, NEW.withholding_number, NEW.withholding_date, NEW.withholding_amount,
        NEW.note, NEW.at_counter, NEW.entry_id, NEW.recorded_by, NEW.recorded_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.year, OLD.number, OLD.customer_id, OLD.branch_id, OLD.journal_id,
        OLD.method, OLD.payment_date, OLD.amount, OLD.reference, OLD.paid_by, OLD.cheque_bank,
        OLD.cheque_date, OLD.withholding_number, OLD.withholding_date, OLD.withholding_amount,
        OLD.note, OLD.at_counter, OLD.entry_id, OLD.recorded_by, OLD.recorded_at) THEN
        RAISE EXCEPTION 'a payment as recorded never changes: reverse it and record it again'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'customer_payments_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER customer_payments_fixed BEFORE UPDATE ON customer_payments
    FOR EACH ROW EXECUTE FUNCTION guard_customer_payment();
CREATE TRIGGER customer_payments_no_delete BEFORE DELETE ON customer_payments
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER customer_payments_no_truncate BEFORE TRUNCATE ON customer_payments
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
