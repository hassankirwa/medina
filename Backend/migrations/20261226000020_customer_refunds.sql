-- Finance F6, plan `finance-revision` section 8: refunds to customers (ADR 0024).
--
-- * Sales or finance asks, for one payment's money (or a credit note's): amount, reason, where
--   to send it. From that moment the money is set aside: no order, invoice or second refund
--   can use it. Money held for an order can never be asked for.
-- * Finance prepares it, choosing the branch account it leaves from; the director approves,
--   never who asked or prepared. With a limit set, the head of branch approves a small cash
--   refund they did not ask for.
-- * M-Pesa and bank refunds go only to a number or account saved on the customer and checked
--   by someone other than who saved it.
-- * Nothing is posted until the money leaves: then Dr 1100 Receivables (and the sending
--   charge), Cr the account, matched to the original payment and later to the statement.
-- * A refund that failed or came back is returned with a reason: its entry is reversed and the
--   money is the customer's balance again. The payment itself is never reversed for a refund.

INSERT INTO permissions (code, scope, description) VALUES
    ('finance.refund.request', 'branch',
     'Ask for a refund of a customer''s money received at the branch'),
    ('finance.refund.approve_cash', 'branch',
     'Approve a small cash refund at the branch, up to the limit in credit control settings (never one''s own request)');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('sales_clerk', 'finance.refund.request'),
    ('telesales_agent', 'finance.refund.request'),
    ('branch_manager', 'finance.refund.request'),
    ('finance_officer', 'finance.refund.request'),
    ('branch_manager', 'finance.refund.approve_cash');

-- ---------------------------------------------------------------------------
-- Where a customer's refunds may be sent.
-- ---------------------------------------------------------------------------

CREATE TABLE customer_refund_accounts (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    customer_id     uuid        NOT NULL,
    kind            text        NOT NULL CHECK (kind IN ('mpesa', 'bank')),
    -- An M-Pesa number (+2547...), or a bank account number.
    number          text        NOT NULL CHECK (length(btrim(number)) BETWEEN 1 AND 50),
    bank_name       text        CHECK (bank_name IS NULL OR length(btrim(bank_name)) BETWEEN 1 AND 100),
    -- The name the number or account is registered in.
    holder_name     text        NOT NULL CHECK (length(btrim(holder_name)) BETWEEN 1 AND 200),
    added_by        uuid        NOT NULL REFERENCES users (id),
    added_at        timestamptz NOT NULL DEFAULT now(),
    checked_by      uuid        REFERENCES users (id),
    checked_at      timestamptz,
    -- How it was checked ("called the owner on the number on file").
    check_note      text        CHECK (check_note IS NULL OR length(btrim(check_note)) BETWEEN 1 AND 500),
    retired_by      uuid        REFERENCES users (id),
    retired_at      timestamptz,
    retire_reason   text        CHECK (retire_reason IS NULL OR length(btrim(retire_reason)) BETWEEN 1 AND 500),
    version         integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    CONSTRAINT customer_refund_accounts_number CHECK (kind <> 'mpesa' OR number ~ '^\+254[1-9][0-9]{8}$'),
    CONSTRAINT customer_refund_accounts_bank CHECK ((kind = 'bank') = (bank_name IS NOT NULL)),
    CONSTRAINT customer_refund_accounts_checked CHECK (
        (checked_by IS NULL) = (checked_at IS NULL) AND (checked_by IS NULL) = (check_note IS NULL)),
    CONSTRAINT customer_refund_accounts_second_person CHECK (checked_by IS NULL OR checked_by <> added_by),
    CONSTRAINT customer_refund_accounts_retired CHECK (
        (retired_by IS NULL) = (retired_at IS NULL) AND (retired_by IS NULL) = (retire_reason IS NULL))
);

CREATE UNIQUE INDEX customer_refund_accounts_once
    ON customer_refund_accounts (organization_id, customer_id, kind, upper(btrim(number)), upper(COALESCE(btrim(bank_name), '')))
    WHERE retired_at IS NULL;

-- The number never changes once saved: a new one is saved and checked again.
CREATE FUNCTION guard_customer_refund_account() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.organization_id, NEW.customer_id, NEW.kind, NEW.number, NEW.bank_name, NEW.holder_name,
        NEW.added_by, NEW.added_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.customer_id, OLD.kind, OLD.number, OLD.bank_name, OLD.holder_name,
        OLD.added_by, OLD.added_at)
       OR OLD.retired_at IS NOT NULL
       OR (OLD.checked_at IS NOT NULL AND (NEW.checked_by, NEW.checked_at, NEW.check_note)
           IS DISTINCT FROM (OLD.checked_by, OLD.checked_at, OLD.check_note)) THEN
        RAISE EXCEPTION 'a saved refund account is retired and saved again, not edited'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'customer_refund_accounts_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER customer_refund_accounts_guard BEFORE UPDATE ON customer_refund_accounts
    FOR EACH ROW EXECUTE FUNCTION guard_customer_refund_account();
CREATE TRIGGER customer_refund_accounts_no_delete BEFORE DELETE ON customer_refund_accounts
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- ---------------------------------------------------------------------------
-- Refunds.
-- ---------------------------------------------------------------------------

CREATE TABLE customer_refunds (
    id               uuid        PRIMARY KEY,
    organization_id  uuid        NOT NULL,
    -- RFD-2026-00001, given when it is asked for.
    year             smallint    NOT NULL,
    number           bigint      NOT NULL CHECK (number > 0),
    customer_id      uuid        NOT NULL,
    -- The credit it gives back: a payment's or a credit note's open item on Receivables.
    source_line_id   uuid        NOT NULL,
    payment_id       uuid,
    -- Where the money was received, and leaves from.
    branch_id        uuid        NOT NULL,
    amount           numeric     NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    method           text        NOT NULL CHECK (method IN ('mpesa', 'bank', 'cash')),
    refund_account_id uuid,
    reason           text        NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    -- Why it is not sent the way the customer paid.
    method_reason    text        CHECK (method_reason IS NULL OR length(btrim(method_reason)) BETWEEN 1 AND 500),
    -- Why the money does not go on the customer's unpaid invoices instead.
    unpaid_reason    text        CHECK (unpaid_reason IS NULL OR length(btrim(unpaid_reason)) BETWEEN 1 AND 500),
    -- Cash within the head of branch's limit when it was asked for.
    small_cash       boolean     NOT NULL,
    status           text        NOT NULL DEFAULT 'requested'
        CHECK (status IN ('requested', 'prepared', 'approved', 'paid', 'rejected', 'withdrawn', 'returned')),
    requested_by     uuid        NOT NULL REFERENCES users (id),
    requested_at     timestamptz NOT NULL DEFAULT now(),
    prepared_by      uuid        REFERENCES users (id),
    prepared_at      timestamptz,
    prepare_note     text        CHECK (prepare_note IS NULL OR length(btrim(prepare_note)) BETWEEN 1 AND 500),
    -- The account the money leaves.
    journal_id       uuid,
    approved_by      uuid        REFERENCES users (id),
    approved_at      timestamptz,
    approval_note    text        CHECK (approval_note IS NULL OR length(btrim(approval_note)) BETWEEN 1 AND 500),
    paid_by          uuid        REFERENCES users (id),
    paid_at          timestamptz,
    paid_on          date,
    -- The M-Pesa code or the bank's reference; cash names who took it instead.
    reference        text        CHECK (reference IS NULL OR length(btrim(reference)) BETWEEN 1 AND 100),
    received_by      text        CHECK (received_by IS NULL OR length(btrim(received_by)) BETWEEN 1 AND 200),
    charge           numeric     NOT NULL DEFAULT 0 CHECK (charge >= 0 AND scale(charge) <= 2 AND charge < 1e12),
    entry_id         uuid,
    debit_line_id    uuid,
    closed_by        uuid        REFERENCES users (id),
    closed_at        timestamptz,
    close_reason     text        CHECK (close_reason IS NULL OR length(btrim(close_reason)) BETWEEN 1 AND 500),
    returned_by      uuid        REFERENCES users (id),
    returned_at      timestamptz,
    return_reason    text        CHECK (return_reason IS NULL OR length(btrim(return_reason)) BETWEEN 1 AND 500),
    reversal_entry_id uuid,
    version          integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, year, number),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, source_line_id) REFERENCES finance_open_items (organization_id, line_id),
    FOREIGN KEY (organization_id, payment_id) REFERENCES customer_payments (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, refund_account_id) REFERENCES customer_refund_accounts (organization_id, id),
    FOREIGN KEY (organization_id, journal_id) REFERENCES finance_journals (organization_id, id),
    FOREIGN KEY (organization_id, entry_id) REFERENCES finance_entries (organization_id, id),
    FOREIGN KEY (organization_id, debit_line_id) REFERENCES finance_lines (organization_id, id),
    FOREIGN KEY (organization_id, reversal_entry_id) REFERENCES finance_entries (organization_id, id),
    CONSTRAINT customer_refunds_destination CHECK ((method = 'cash') = (refund_account_id IS NULL)),
    CONSTRAINT customer_refunds_small_cash CHECK (NOT small_cash OR method = 'cash'),
    CONSTRAINT customer_refunds_prepared CHECK (
        (prepared_by IS NULL) = (prepared_at IS NULL)
        AND (status <> 'prepared' OR prepared_by IS NOT NULL)),
    CONSTRAINT customer_refunds_approved CHECK (
        (approved_by IS NULL) = (approved_at IS NULL)
        AND (status NOT IN ('approved', 'paid', 'returned') OR (approved_by IS NOT NULL AND journal_id IS NOT NULL))
        -- Only a small cash refund goes without finance's preparation.
        AND (approved_by IS NULL OR prepared_by IS NOT NULL OR small_cash)),
    -- Always two people: never who asked, never who prepared (plan 8.4).
    CONSTRAINT customer_refunds_two_people CHECK (
        approved_by IS NULL
        OR (approved_by <> requested_by AND approved_by IS DISTINCT FROM prepared_by)),
    CONSTRAINT customer_refunds_paid CHECK (
        (status IN ('paid', 'returned')) = (paid_by IS NOT NULL AND paid_at IS NOT NULL AND paid_on IS NOT NULL
                                            AND entry_id IS NOT NULL AND debit_line_id IS NOT NULL)),
    CONSTRAINT customer_refunds_proof CHECK (
        status NOT IN ('paid', 'returned')
        OR (method = 'cash' AND received_by IS NOT NULL AND reference IS NULL AND charge = 0)
        OR (method <> 'cash' AND reference IS NOT NULL)),
    CONSTRAINT customer_refunds_closed CHECK (
        (status IN ('rejected', 'withdrawn')) = (closed_by IS NOT NULL AND closed_at IS NOT NULL AND close_reason IS NOT NULL)),
    CONSTRAINT customer_refunds_returned CHECK (
        (status = 'returned') = (returned_by IS NOT NULL AND returned_at IS NOT NULL AND return_reason IS NOT NULL))
);

CREATE INDEX customer_refunds_recent ON customer_refunds (organization_id, id DESC);
CREATE INDEX customer_refunds_open ON customer_refunds (organization_id, requested_at)
    WHERE status IN ('requested', 'prepared', 'approved');
CREATE INDEX customer_refunds_source ON customer_refunds (source_line_id);
CREATE INDEX customer_refunds_customer ON customer_refunds (organization_id, customer_id, id DESC);
CREATE UNIQUE INDEX customer_refunds_debit ON customer_refunds (debit_line_id) WHERE debit_line_id IS NOT NULL;
-- One M-Pesa code or bank reference sends one refund.
CREATE UNIQUE INDEX customer_refunds_reference_once
    ON customer_refunds (organization_id, journal_id, upper(btrim(reference))) WHERE status = 'paid' AND reference IS NOT NULL;

-- What asked-for refunds, not yet sent, set aside on a credit line.
CREATE FUNCTION customer_refunding_on(line uuid) RETURNS numeric LANGUAGE sql STABLE AS $$
    SELECT COALESCE(sum(amount), 0) FROM customer_refunds
    WHERE source_line_id = line AND status IN ('requested', 'prepared', 'approved')
$$;

-- Held now means: set aside for orders, or for a refund. Every check of held money (a match,
-- a re-allocation, a new hold, a new refund) sees both.
CREATE OR REPLACE FUNCTION customer_balance_held_on(line uuid) RETURNS numeric LANGUAGE sql STABLE AS $$
    SELECT COALESCE((SELECT sum(amount - applied_amount - released_amount)
                     FROM customer_balance_holds
                     WHERE source_line_id = line AND status IN ('awaiting_approval', 'held')), 0)
           + customer_refunding_on(line)
$$;

CREATE FUNCTION guard_customer_refund() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.organization_id, NEW.year, NEW.number, NEW.customer_id, NEW.source_line_id, NEW.payment_id,
        NEW.branch_id, NEW.amount, NEW.method, NEW.reason, NEW.method_reason, NEW.unpaid_reason,
        NEW.small_cash, NEW.requested_by, NEW.requested_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.year, OLD.number, OLD.customer_id, OLD.source_line_id, OLD.payment_id,
        OLD.branch_id, OLD.amount, OLD.method, OLD.reason, OLD.method_reason, OLD.unpaid_reason,
        OLD.small_cash, OLD.requested_by, OLD.requested_at) THEN
        RAISE EXCEPTION 'what was asked for is never changed: reject it and ask again'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'customer_refunds_fixed';
    END IF;
    -- Where it goes, and from where, is settled before it is approved.
    IF OLD.approved_by IS NOT NULL
       AND (NEW.refund_account_id, NEW.journal_id, NEW.prepared_by, NEW.approved_by, NEW.approved_at)
           IS DISTINCT FROM
           (OLD.refund_account_id, OLD.journal_id, OLD.prepared_by, OLD.approved_by, OLD.approved_at) THEN
        RAISE EXCEPTION 'an approved refund does not change'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'customer_refunds_fixed';
    END IF;
    IF OLD.paid_by IS NOT NULL
       AND (NEW.paid_by, NEW.paid_on, NEW.reference, NEW.received_by, NEW.charge, NEW.entry_id, NEW.debit_line_id)
           IS DISTINCT FROM
           (OLD.paid_by, OLD.paid_on, OLD.reference, OLD.received_by, OLD.charge, OLD.entry_id, OLD.debit_line_id) THEN
        RAISE EXCEPTION 'a sent refund does not change: return it'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'customer_refunds_fixed';
    END IF;
    IF NOT (NEW.status = OLD.status AND OLD.status IN ('paid', 'returned')
            OR (OLD.status, NEW.status) IN (
                ('requested', 'prepared'), ('requested', 'approved'), ('requested', 'rejected'), ('requested', 'withdrawn'),
                ('prepared', 'approved'), ('prepared', 'rejected'), ('prepared', 'withdrawn'),
                ('approved', 'paid'), ('approved', 'rejected'), ('approved', 'withdrawn'),
                ('paid', 'returned'))) THEN
        RAISE EXCEPTION 'a % refund does not become %', OLD.status, NEW.status
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'customer_refunds_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER customer_refunds_guard BEFORE UPDATE ON customer_refunds
    FOR EACH ROW EXECUTE FUNCTION guard_customer_refund();
CREATE TRIGGER customer_refunds_no_delete BEFORE DELETE ON customer_refunds
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- A refund gives back the customer's own unheld credit; an M-Pesa or bank refund is prepared,
-- approved and sent only to an account of the customer's that is checked and in use.
CREATE FUNCTION check_customer_refund() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    item finance_open_items;
    kind finance_account_kind;
    dest customer_refund_accounts;
BEGIN
    SELECT * INTO item FROM finance_open_items WHERE line_id = NEW.source_line_id FOR UPDATE;
    SELECT a.kind INTO kind FROM finance_accounts a WHERE a.id = item.account_id;
    IF item.side <> 'credit' OR kind <> 'receivable' OR item.customer_id IS DISTINCT FROM NEW.customer_id THEN
        RAISE EXCEPTION 'a refund gives a customer their own money'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'customer_refunds_own_money';
    END IF;
    IF NEW.refund_account_id IS NOT NULL THEN
        SELECT * INTO dest FROM customer_refund_accounts WHERE id = NEW.refund_account_id FOR SHARE;
        IF dest.customer_id <> NEW.customer_id OR dest.kind <> NEW.method THEN
            RAISE EXCEPTION 'the refund account is not this customer''s, or not of this kind'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'customer_refunds_own_account';
        END IF;
        IF NEW.status IN ('prepared', 'approved', 'paid')
           AND (TG_OP = 'INSERT' OR NEW.status <> OLD.status)
           AND (dest.checked_at IS NULL OR dest.retired_at IS NOT NULL) THEN
            RAISE EXCEPTION 'the number or account is not checked, or is no longer used'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'customer_refunds_checked_account';
        END IF;
    END IF;
    PERFORM check_customer_balance_held(NEW.source_line_id);
    RETURN NULL;
END $$;

CREATE TRIGGER customer_refunds_check AFTER INSERT OR UPDATE ON customer_refunds
    FOR EACH ROW EXECUTE FUNCTION check_customer_refund();

-- The match between a sent refund and its payment is undone only by returning the refund:
-- otherwise the refunded money would be available again.
CREATE FUNCTION guard_customer_refund_match() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM customer_refunds
               WHERE debit_line_id = OLD.debit_line_id AND status = 'paid') THEN
        RAISE EXCEPTION 'this money was refunded: return the refund first'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'customer_refunds_match';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER finance_matches_refunded BEFORE UPDATE OF undone_at ON finance_matches
    FOR EACH ROW EXECUTE FUNCTION guard_customer_refund_match();

-- The statement line that shows a refund leaving; undone rows are kept.
CREATE TABLE customer_refund_lines (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    refund_id       uuid        NOT NULL,
    line_id         uuid        NOT NULL,
    matched_by      uuid        NOT NULL REFERENCES users (id),
    matched_at      timestamptz NOT NULL DEFAULT now(),
    undone_by       uuid        REFERENCES users (id),
    undone_at       timestamptz,
    FOREIGN KEY (organization_id, refund_id) REFERENCES customer_refunds (organization_id, id),
    FOREIGN KEY (organization_id, line_id) REFERENCES statement_lines (organization_id, id),
    CONSTRAINT customer_refund_lines_undone CHECK ((undone_by IS NULL) = (undone_at IS NULL))
);

CREATE UNIQUE INDEX customer_refund_lines_refund ON customer_refund_lines (refund_id) WHERE undone_at IS NULL;
CREATE UNIQUE INDEX customer_refund_lines_line ON customer_refund_lines (line_id) WHERE undone_at IS NULL;

CREATE TRIGGER customer_refund_lines_no_delete BEFORE DELETE ON customer_refund_lines
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- A sent refund the statement does not show is an open item of Daily reconciliation.
ALTER TABLE reconciliation_explanations DROP CONSTRAINT reconciliation_explanations_kind_check;
ALTER TABLE reconciliation_explanations ADD CONSTRAINT reconciliation_explanations_kind_check CHECK (kind IN
    ('amount_differs', 'not_on_statement', 'code_used_twice', 'transfer_late', 'refund_late',
     'released_unpaid', 'not_invoiced', 'cash_with_driver'));
