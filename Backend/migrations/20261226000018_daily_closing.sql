-- Finance F5, plan `finance-revision` section 7: daily closing and reconciliation (ADR 0023).
--
-- * Each branch closes each day it trades: cash is counted blind, compared with what the
--   ledger expects, and a difference is posted to `6910` Cash differences only with a reason
--   and a second person (the head of branch). After that no cash entry is dated on or before
--   the closed day.
-- * Cash taken to the bank and till money moved to Gulf are one `money_transfers` record,
--   posted through `1050` Money in transit: out when recorded, in when the statement shows it.
--   They are matched to their statement lines and never count as a sale or a payment.
-- * Finance explains each open exception once, with a reason.
-- * Month end needs every trading day closed, every exception explained, and each branch till
--   and Gulf account agreeing with its statement's closing balance.
-- * All of this starts on `daily_close.start_date`: days and payments before it are not asked
--   for (the old system closed them, or nobody did).

INSERT INTO permissions (code, scope, description) VALUES
    ('finance.till.close', 'branch',
     'Close the branch''s day: approve cash differences, reopen a day');

-- The super administrator receives it through the trigger of migration 20261205000001.
INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('branch_manager', 'finance.till.close');

-- ---------------------------------------------------------------------------
-- Accounts (plan question 6: the accountant may map them elsewhere in the package).
-- ---------------------------------------------------------------------------

CREATE FUNCTION seed_finance_daily_closing(org uuid) RETURNS void LANGUAGE sql AS $$
    INSERT INTO finance_accounts (id, organization_id, code, name, kind) VALUES
        (gen_random_uuid(), org, '1050', 'Money in transit', 'other'),
        (gen_random_uuid(), org, '6910', 'Cash differences', 'expense')
    ON CONFLICT (organization_id, code) DO NOTHING;
$$;

CREATE OR REPLACE FUNCTION seed_finance_for_new_organization() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM seed_finance_defaults(NEW.id);
    PERFORM seed_finance_sales_credits(NEW.id);
    PERFORM seed_finance_write_offs(NEW.id);
    PERFORM seed_finance_stock_counts(NEW.id);
    PERFORM seed_finance_daily_closing(NEW.id);
    RETURN NEW;
END;
$$;

SELECT seed_finance_daily_closing(id) FROM organizations;

-- ---------------------------------------------------------------------------
-- When daily closing starts. An organization without a value starts the day it was created;
-- existing ones start today.
-- ---------------------------------------------------------------------------

ALTER TABLE organization_compliance ADD COLUMN daily_close_from date;
INSERT INTO organization_compliance (organization_id) SELECT id FROM organizations
    ON CONFLICT DO NOTHING;
UPDATE organization_compliance
    SET daily_close_from = (now() AT TIME ZONE 'Africa/Nairobi')::date;

CREATE FUNCTION daily_close_start(org uuid) RETURNS date LANGUAGE sql STABLE AS $$
    SELECT COALESCE((SELECT daily_close_from FROM organization_compliance WHERE organization_id = org),
                    (SELECT (created_at AT TIME ZONE 'Africa/Nairobi')::date
                     FROM organizations WHERE id = org));
$$;

-- ---------------------------------------------------------------------------
-- A branch's day.
-- ---------------------------------------------------------------------------

CREATE TABLE branch_days (
    id                uuid        PRIMARY KEY,
    organization_id   uuid        NOT NULL,
    branch_id         uuid        NOT NULL,
    day               date        NOT NULL,
    -- counted: waits for the head of branch; reopened: must be counted again.
    status            text        NOT NULL CHECK (status IN ('counted', 'closed', 'reopened')),
    -- The count that stands, and the ledger's figures when it was made.
    count_id          uuid        NOT NULL,
    counted_by        uuid        NOT NULL REFERENCES users (id),
    counted_at        timestamptz NOT NULL DEFAULT now(),
    opening           numeric     NOT NULL CHECK (scale(opening) <= 2),
    received          numeric     NOT NULL CHECK (scale(received) <= 2),
    returned          numeric     NOT NULL CHECK (scale(returned) <= 2),
    banked            numeric     NOT NULL CHECK (scale(banked) <= 2),
    other             numeric     NOT NULL CHECK (scale(other) <= 2),
    counted           numeric     NOT NULL CHECK (counted >= 0 AND scale(counted) <= 2 AND counted < 1e12),
    expected          numeric     GENERATED ALWAYS AS (opening + received - returned - banked + other) STORED,
    -- Below zero: short.
    difference        numeric     GENERATED ALWAYS AS
                          (counted - (opening + received - returned - banked + other)) STORED,
    difference_reason text        CHECK (difference_reason IS NULL OR length(btrim(difference_reason)) BETWEEN 1 AND 500),
    -- Money in shown by the till's own phone or report, while its statement is not imported.
    till_stated       numeric     CHECK (till_stated IS NULL OR (till_stated >= 0 AND scale(till_stated) <= 2)),
    till_explanation  text        CHECK (till_explanation IS NULL OR length(btrim(till_explanation)) BETWEEN 1 AND 500),
    gulf_explanation  text        CHECK (gulf_explanation IS NULL OR length(btrim(gulf_explanation)) BETWEEN 1 AND 500),
    -- As they stood at closing.
    till_recorded     numeric,
    till_statement    numeric,
    gulf_recorded     numeric,
    gulf_statement    numeric,
    difference_entry_id uuid      REFERENCES finance_entries (id),
    closed_by         uuid        REFERENCES users (id),
    closed_at         timestamptz,
    reopened_by       uuid        REFERENCES users (id),
    reopened_at       timestamptz,
    reopen_reason     text        CHECK (reopen_reason IS NULL OR length(btrim(reopen_reason)) BETWEEN 1 AND 500),
    version           integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    CONSTRAINT branch_days_once UNIQUE (organization_id, branch_id, day),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT branch_days_closed CHECK (
        (status = 'closed') = (closed_by IS NOT NULL AND closed_at IS NOT NULL)),
    -- A cash difference is explained, posted, and approved by someone who did not count.
    CONSTRAINT branch_days_difference CHECK (
        status <> 'closed'
        OR counted = opening + received - returned - banked + other
        OR (difference_reason IS NOT NULL AND difference_entry_id IS NOT NULL
            AND closed_by <> counted_by)),
    CONSTRAINT branch_days_reopened CHECK (
        status <> 'reopened'
        OR (reopened_by IS NOT NULL AND reopened_at IS NOT NULL AND reopen_reason IS NOT NULL))
);

CREATE INDEX branch_days_recent ON branch_days (organization_id, branch_id, day DESC);

-- Every count is kept: a second count never hides the first.
CREATE TABLE branch_day_counts (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    branch_day_id   uuid        NOT NULL,
    counted         numeric     NOT NULL CHECK (counted >= 0 AND scale(counted) <= 2),
    expected        numeric     NOT NULL CHECK (scale(expected) <= 2),
    -- Why it was counted again.
    reason          text        CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 500),
    counted_by      uuid        NOT NULL REFERENCES users (id),
    counted_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, branch_day_id) REFERENCES branch_days (organization_id, id)
);

CREATE INDEX branch_day_counts_day ON branch_day_counts (branch_day_id, counted_at);

CREATE TRIGGER branch_days_no_delete BEFORE DELETE ON branch_days
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER branch_day_counts_fixed BEFORE UPDATE OR DELETE ON branch_day_counts
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- A closed day only reopens; nothing in it is edited.
CREATE FUNCTION guard_branch_day() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.organization_id <> OLD.organization_id OR NEW.branch_id <> OLD.branch_id OR NEW.day <> OLD.day THEN
        RAISE EXCEPTION 'a branch day never moves' USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status = 'closed' AND NEW.status <> 'reopened' THEN
        RAISE EXCEPTION 'a closed day is reopened, not edited' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER branch_days_guard BEFORE UPDATE ON branch_days
    FOR EACH ROW EXECUTE FUNCTION guard_branch_day();

-- Counting and closing hold this lock alone; cash postings share it, so the figures a count or
-- a close reads cannot move under it.
CREATE FUNCTION lock_branch_cash(branch uuid, alone boolean) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    IF alone THEN
        PERFORM pg_advisory_xact_lock(hashtextextended('branch-cash:' || branch, 0));
    ELSE
        PERFORM pg_advisory_xact_lock_shared(hashtextextended('branch-cash:' || branch, 0));
    END IF;
END $$;

-- No cash entry is dated on or before the branch's latest closed day: it would change what
-- was counted. By any route.
CREATE FUNCTION guard_finance_cash_day() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    branch uuid;
    posted date;
    last_closed date;
BEGIN
    SELECT a.branch_id INTO branch FROM finance_accounts a
    WHERE a.id = NEW.account_id AND a.kind = 'cash';
    IF branch IS NULL THEN
        RETURN NEW;
    END IF;
    PERFORM lock_branch_cash(branch, false);
    SELECT entry_date INTO posted FROM finance_entries WHERE id = NEW.entry_id;
    SELECT max(day) INTO last_closed FROM branch_days WHERE branch_id = branch AND status = 'closed';
    IF posted <= last_closed THEN
        RAISE EXCEPTION 'the branch''s cash is closed up to %: date it later, or the head of branch reopens the day',
            to_char(last_closed, 'DD Mon YYYY')
            USING ERRCODE = 'check_violation', CONSTRAINT = 'finance_cash_day_closed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER finance_lines_cash_day BEFORE INSERT ON finance_lines
    FOR EACH ROW EXECUTE FUNCTION guard_finance_cash_day();

-- The days a branch must close: cash moved, or a payment was taken the day it was made (a
-- payment found later on a statement does not open a day the branch was shut).
CREATE FUNCTION branch_trading_days(org uuid, from_day date, to_day date)
    RETURNS TABLE (branch_id uuid, day date) LANGUAGE sql STABLE AS $$
    SELECT a.branch_id, e.entry_date
    FROM finance_accounts a
    JOIN finance_lines l ON l.organization_id = org AND l.account_id = a.id
    JOIN finance_entries e ON e.id = l.entry_id
    WHERE a.organization_id = org AND a.kind = 'cash'
      AND e.entry_date BETWEEN from_day AND to_day
    UNION
    SELECT p.branch_id, p.payment_date
    FROM customer_payments p JOIN branches b ON b.id = p.branch_id
    WHERE p.organization_id = org AND p.payment_date BETWEEN from_day AND to_day
      AND (p.recorded_at AT TIME ZONE b.timezone)::date = p.payment_date;
$$;

-- ---------------------------------------------------------------------------
-- Money moved between Medina's own accounts.
-- ---------------------------------------------------------------------------

CREATE TABLE money_transfers (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    -- TRF-2026-00001.
    year            smallint    NOT NULL,
    number          bigint      NOT NULL CHECK (number > 0),
    -- banking: a branch takes cash to the bank; transfer: finance moves till or bank money.
    kind            text        NOT NULL CHECK (kind IN ('banking', 'transfer')),
    -- The branch whose money leaves.
    branch_id       uuid        NOT NULL,
    from_journal_id uuid        NOT NULL,
    to_journal_id   uuid        NOT NULL,
    -- What arrives; the charge leaves with it and is a bank charge.
    amount          numeric     NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    charge          numeric     NOT NULL DEFAULT 0 CHECK (charge >= 0 AND scale(charge) <= 2 AND charge < 1e12),
    sent_on         date        NOT NULL,
    -- The deposit slip's number, or the M-Pesa or bank reference.
    reference       text        CHECK (reference IS NULL OR length(btrim(reference)) BETWEEN 1 AND 100),
    note            text        CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 500),
    status          text        NOT NULL DEFAULT 'in_transit' CHECK (status IN ('in_transit', 'arrived', 'cancelled')),
    arrived_on      date,
    out_entry_id    uuid        NOT NULL REFERENCES finance_entries (id),
    recorded_by     uuid        NOT NULL REFERENCES users (id),
    recorded_at     timestamptz NOT NULL DEFAULT now(),
    cancelled_by    uuid        REFERENCES users (id),
    cancelled_at    timestamptz,
    cancel_reason   text        CHECK (cancel_reason IS NULL OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    version         integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, year, number),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, from_journal_id) REFERENCES finance_journals (organization_id, id),
    FOREIGN KEY (organization_id, to_journal_id) REFERENCES finance_journals (organization_id, id),
    CONSTRAINT money_transfers_two_accounts CHECK (from_journal_id <> to_journal_id),
    CONSTRAINT money_transfers_slip CHECK (kind <> 'banking' OR (reference IS NOT NULL AND charge = 0)),
    CONSTRAINT money_transfers_arrived CHECK ((status = 'arrived') = (arrived_on IS NOT NULL)),
    CONSTRAINT money_transfers_cancelled CHECK (
        (status = 'cancelled') = (cancelled_by IS NOT NULL AND cancelled_at IS NOT NULL AND cancel_reason IS NOT NULL))
);

CREATE INDEX money_transfers_open ON money_transfers (organization_id, sent_on) WHERE status = 'in_transit';
CREATE INDEX money_transfers_recent ON money_transfers (organization_id, id DESC);
-- One deposit slip is banked once.
CREATE UNIQUE INDEX money_transfers_slip_once ON money_transfers (organization_id, to_journal_id, upper(btrim(reference)))
    WHERE kind = 'banking' AND status <> 'cancelled';

CREATE TRIGGER money_transfers_no_delete BEFORE DELETE ON money_transfers
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE FUNCTION guard_money_transfer() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'cancelled'
       OR NEW.from_journal_id <> OLD.from_journal_id OR NEW.to_journal_id <> OLD.to_journal_id
       OR NEW.amount <> OLD.amount OR NEW.charge <> OLD.charge OR NEW.sent_on <> OLD.sent_on
       OR NEW.reference IS DISTINCT FROM OLD.reference OR NEW.out_entry_id <> OLD.out_entry_id THEN
        RAISE EXCEPTION 'a transfer is cancelled, not edited' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER money_transfers_guard BEFORE UPDATE ON money_transfers
    FOR EACH ROW EXECUTE FUNCTION guard_money_transfer();

-- The statement lines a transfer was matched to; undone rows are kept.
CREATE TABLE money_transfer_lines (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    transfer_id     uuid        NOT NULL,
    side            text        NOT NULL CHECK (side IN ('out', 'in')),
    line_id         uuid        NOT NULL,
    -- The arrival's entry (in only).
    entry_id        uuid        REFERENCES finance_entries (id),
    matched_by      uuid        NOT NULL REFERENCES users (id),
    matched_at      timestamptz NOT NULL DEFAULT now(),
    undone_by       uuid        REFERENCES users (id),
    undone_at       timestamptz,
    FOREIGN KEY (organization_id, transfer_id) REFERENCES money_transfers (organization_id, id),
    FOREIGN KEY (organization_id, line_id) REFERENCES statement_lines (organization_id, id),
    CONSTRAINT money_transfer_lines_entry CHECK ((side = 'in') = (entry_id IS NOT NULL)),
    CONSTRAINT money_transfer_lines_undone CHECK ((undone_by IS NULL) = (undone_at IS NULL))
);

CREATE UNIQUE INDEX money_transfer_lines_side ON money_transfer_lines (transfer_id, side) WHERE undone_at IS NULL;
CREATE UNIQUE INDEX money_transfer_lines_line ON money_transfer_lines (line_id) WHERE undone_at IS NULL;

CREATE TRIGGER money_transfer_lines_no_delete BEFORE DELETE ON money_transfer_lines
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- ---------------------------------------------------------------------------
-- Finance's explanations of exceptions, and the statements' closing balances.
-- ---------------------------------------------------------------------------

CREATE TABLE reconciliation_explanations (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    kind            text        NOT NULL CHECK (kind IN
                        ('amount_differs', 'not_on_statement', 'code_used_twice', 'transfer_late',
                         'released_unpaid', 'not_invoiced', 'cash_with_driver')),
    -- What the exception is about: a statement line, payment, transfer, release, order or stop.
    object_id       uuid        NOT NULL,
    reason          text        NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    explained_by    uuid        NOT NULL REFERENCES users (id),
    explained_at    timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT reconciliation_explanations_once UNIQUE (organization_id, kind, object_id)
);

CREATE TRIGGER reconciliation_explanations_fixed BEFORE UPDATE OR DELETE ON reconciliation_explanations
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TABLE account_statement_balances (
    organization_id uuid        NOT NULL,
    journal_id      uuid        NOT NULL,
    month           date        NOT NULL CHECK (extract(day FROM month) = 1),
    -- What the statement says the account held at the end of the month.
    closing_balance numeric     NOT NULL CHECK (scale(closing_balance) <= 2 AND abs(closing_balance) < 1e12),
    -- Statement less ledger, as explained. A later change of the ledger needs a new look.
    difference      numeric     NOT NULL CHECK (scale(difference) <= 2),
    explanation     text        CHECK (explanation IS NULL OR length(btrim(explanation)) BETWEEN 1 AND 500),
    recorded_by     uuid        NOT NULL REFERENCES users (id),
    recorded_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, journal_id, month),
    FOREIGN KEY (organization_id, journal_id) REFERENCES finance_journals (organization_id, id),
    CONSTRAINT account_statement_balances_explained CHECK (difference = 0 OR explanation IS NOT NULL)
);

CREATE TRIGGER account_statement_balances_no_delete BEFORE DELETE ON account_statement_balances
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
