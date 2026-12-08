-- Finance sub-ledger core (plan `finance`, phase 1; BD-33, BD-53, BD-54; ADR 0015).
--
-- Medina keeps double-entry records for what customers owe it and what it owes suppliers.
-- This migration holds only POSTED entries: drafts and approvals live on the documents that
-- post them (bills, credit notes, adjustments). An entry is numbered and checked when it is
-- inserted, its lines are added in the same transaction, the rules are checked at commit, and
-- nothing posted ever changes; a mistake is corrected by a reversal entry.
--
-- Money is in whole cents (never floats): every document, M-Pesa and bank line is in cents, so
-- the ledger is too. Amount columns are plain numeric with a whole-cents check, not numeric(14,2),
-- because a numeric(14,2) column silently rounds 0.005 to 0.01 before any check sees it; here a
-- sub-cent amount is refused. Up to 999,999,999,999.99 like the other money columns.

-- ---------------------------------------------------------------------------
-- Accounts: Medina's short list (A3), mapped to the accounting package in phase 3.
-- ---------------------------------------------------------------------------

CREATE TYPE finance_account_kind AS ENUM (
    'receivable', 'payable', 'bank', 'cash', 'mpesa', 'revenue', 'tax', 'expense', 'equity', 'other');

CREATE TABLE finance_accounts (
    id              uuid                 PRIMARY KEY,
    organization_id uuid                 NOT NULL REFERENCES organizations (id),
    code            text                 NOT NULL CHECK (code ~ '^[0-9A-Z][0-9A-Z._-]{0,29}$'),
    name            text                 NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 120),
    -- Receivable and payable lines name a customer or supplier and keep a balance due.
    kind            finance_account_kind NOT NULL,
    -- A cash account belongs to one branch's till.
    branch_id       uuid,
    active          boolean              NOT NULL DEFAULT true,
    created_at      timestamptz          NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, code),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT finance_accounts_cash_branch CHECK ((kind = 'cash') = (branch_id IS NOT NULL))
);

-- An account's code and kind never change once created (entries would change meaning).
CREATE FUNCTION guard_finance_account() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.organization_id IS DISTINCT FROM OLD.organization_id
       OR NEW.code IS DISTINCT FROM OLD.code
       OR NEW.kind IS DISTINCT FROM OLD.kind
       OR NEW.branch_id IS DISTINCT FROM OLD.branch_id THEN
        RAISE EXCEPTION 'a finance account''s code, kind and branch never change'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'finance_accounts_fixed';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER finance_accounts_fixed BEFORE UPDATE ON finance_accounts
    FOR EACH ROW EXECUTE FUNCTION guard_finance_account();

-- ---------------------------------------------------------------------------
-- Journals: where an entry is posted (Sales, Purchases, M-Pesa, Bank, Cash per branch…).
-- ---------------------------------------------------------------------------

CREATE TYPE finance_journal_kind AS ENUM ('sale', 'purchase', 'bank', 'cash', 'mpesa', 'adjustment');

CREATE TABLE finance_journals (
    id                 uuid                 PRIMARY KEY,
    organization_id    uuid                 NOT NULL REFERENCES organizations (id),
    code               text                 NOT NULL CHECK (code ~ '^[0-9A-Z][0-9A-Z._-]{0,29}$'),
    name               text                 NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 120),
    kind               finance_journal_kind NOT NULL,
    -- The money account a bank, cash or M-Pesa journal pays into and out of.
    default_account_id uuid,
    branch_id          uuid,
    active             boolean              NOT NULL DEFAULT true,
    created_at         timestamptz          NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, code),
    FOREIGN KEY (organization_id, default_account_id) REFERENCES finance_accounts (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT finance_journals_money_account
        CHECK ((kind IN ('bank', 'cash', 'mpesa')) = (default_account_id IS NOT NULL)),
    CONSTRAINT finance_journals_cash_branch CHECK ((kind = 'cash') = (branch_id IS NOT NULL))
);

CREATE FUNCTION guard_finance_journal() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.organization_id IS DISTINCT FROM OLD.organization_id
       OR NEW.code IS DISTINCT FROM OLD.code
       OR NEW.kind IS DISTINCT FROM OLD.kind
       OR NEW.branch_id IS DISTINCT FROM OLD.branch_id
       OR NEW.default_account_id IS DISTINCT FROM OLD.default_account_id THEN
        RAISE EXCEPTION 'a journal''s code, kind, branch and account never change'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'finance_journals_fixed';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER finance_journals_fixed BEFORE UPDATE ON finance_journals
    FOR EACH ROW EXECUTE FUNCTION guard_finance_journal();

-- ---------------------------------------------------------------------------
-- Periods: calendar months. A month without a row is open.
-- ---------------------------------------------------------------------------

CREATE TYPE finance_period_status AS ENUM ('open', 'closing', 'closed');

CREATE TABLE finance_periods (
    organization_id uuid                  NOT NULL REFERENCES organizations (id),
    month           date                  NOT NULL CHECK (extract(day FROM month) = 1),
    status          finance_period_status NOT NULL DEFAULT 'open',
    changed_by      uuid                  NOT NULL REFERENCES users (id),
    changed_at      timestamptz           NOT NULL DEFAULT now(),
    reason          text CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 500),
    PRIMARY KEY (organization_id, month)
);

-- ---------------------------------------------------------------------------
-- Document numbers (BD-54): per organization, document type and year, without gaps.
-- ---------------------------------------------------------------------------

CREATE TABLE finance_document_numbers (
    organization_id uuid     NOT NULL REFERENCES organizations (id),
    -- INV, CN, RCP, BILL, PR, WO, JE…
    document_type   text     NOT NULL CHECK (document_type ~ '^[A-Z]{2,4}$'),
    year            smallint NOT NULL CHECK (year BETWEEN 2000 AND 2999),
    last_number     bigint   NOT NULL CHECK (last_number > 0),
    PRIMARY KEY (organization_id, document_type, year)
);

-- The next number, taken under the counter's row lock, so concurrent postings wait and a
-- rolled-back transaction gives its number back. Only this function writes the counters.
CREATE FUNCTION next_finance_number(org uuid, doc text, yr integer) RETURNS bigint
    LANGUAGE plpgsql AS $$
DECLARE
    taken bigint;
BEGIN
    PERFORM set_config('medina.finance_numbering', 'on', true);
    INSERT INTO finance_document_numbers AS n (organization_id, document_type, year, last_number)
    VALUES (org, doc, yr, 1)
    ON CONFLICT (organization_id, document_type, year) DO UPDATE SET last_number = n.last_number + 1
    RETURNING last_number INTO taken;
    PERFORM set_config('medina.finance_numbering', 'off', true);
    RETURN taken;
END;
$$;

CREATE FUNCTION guard_finance_numbers() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' OR current_setting('medina.finance_numbering', true) IS DISTINCT FROM 'on' THEN
        RAISE EXCEPTION 'finance numbers are taken only through next_finance_number'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'finance_document_numbers_fixed';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER finance_document_numbers_guard BEFORE INSERT OR UPDATE OR DELETE ON finance_document_numbers
    FOR EACH ROW EXECUTE FUNCTION guard_finance_numbers();

-- ---------------------------------------------------------------------------
-- Entries: one posted accounting entry, numbered JE-<year>-<number> by its date.
-- ---------------------------------------------------------------------------

CREATE TABLE finance_entries (
    id                uuid        PRIMARY KEY,
    organization_id   uuid        NOT NULL REFERENCES organizations (id),
    branch_id         uuid        NOT NULL,
    journal_id        uuid        NOT NULL,
    -- Assigned by the database from the entry date's year (BD-54).
    year              smallint    NOT NULL,
    number            bigint      NOT NULL CHECK (number > 0),
    entry_date        date        NOT NULL,
    -- The document that posted it: an invoice, a payment, the entry a reversal reverses…
    source_type       text        NOT NULL CHECK (source_type ~ '^[a-z][a-z0-9_]{0,49}$'),
    source_id         uuid        NOT NULL,
    description       text CHECK (description IS NULL OR length(btrim(description)) BETWEEN 1 AND 500),
    reverses_entry_id uuid,
    reason            text CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 500),
    posted_by         uuid        NOT NULL REFERENCES users (id),
    -- The second person, for documents that need approval before they post.
    approved_by       uuid        REFERENCES users (id),
    session_id        text,
    request_id        text,
    posted_at         timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    CONSTRAINT finance_entries_number UNIQUE (organization_id, year, number),
    CONSTRAINT finance_entries_source_once UNIQUE (organization_id, source_type, source_id),
    CONSTRAINT finance_entries_reversed_once UNIQUE (reverses_entry_id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, journal_id) REFERENCES finance_journals (organization_id, id),
    FOREIGN KEY (organization_id, reverses_entry_id) REFERENCES finance_entries (organization_id, id),
    CONSTRAINT finance_entries_year CHECK (year = extract(year FROM entry_date)),
    CONSTRAINT finance_entries_reversal_source
        CHECK (reverses_entry_id IS NULL
               OR (source_type = 'entry_reversal' AND source_id = reverses_entry_id AND reason IS NOT NULL)),
    CONSTRAINT finance_entries_second_person CHECK (approved_by IS NULL OR approved_by <> posted_by)
);

CREATE INDEX finance_entries_list_idx ON finance_entries (organization_id, entry_date DESC, number DESC);
CREATE INDEX finance_entries_journal_idx ON finance_entries (organization_id, journal_id, entry_date);

-- Numbers the entry, refuses a closed month, and opens the entry for its lines, which may only
-- be added in the same transaction (so the check at commit sees every line).
CREATE FUNCTION number_finance_entry() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    period finance_period_status;
BEGIN
    -- FOR SHARE: a close running at the same time waits for this posting, or this posting
    -- waits for the close and then sees it.
    SELECT status INTO period FROM finance_periods
    WHERE organization_id = NEW.organization_id AND month = date_trunc('month', NEW.entry_date)::date
    FOR SHARE;
    IF period = 'closed' THEN
        RAISE EXCEPTION 'period closed: % can''t be posted to', to_char(NEW.entry_date, 'Mon YYYY')
            USING ERRCODE = 'check_violation', CONSTRAINT = 'finance_period_closed';
    END IF;
    NEW.year := extract(year FROM NEW.entry_date);
    NEW.number := next_finance_number(NEW.organization_id, 'JE', NEW.year);
    PERFORM set_config('medina.open_finance_entry', NEW.id::text, true);
    RETURN NEW;
END;
$$;

CREATE TRIGGER finance_entries_number BEFORE INSERT ON finance_entries
    FOR EACH ROW EXECUTE FUNCTION number_finance_entry();

-- ---------------------------------------------------------------------------
-- Lines: a debit or a credit to one account, in whole cents.
-- ---------------------------------------------------------------------------

CREATE TABLE finance_lines (
    id              uuid          NOT NULL UNIQUE,
    entry_id        uuid          NOT NULL,
    line_no         smallint      NOT NULL CHECK (line_no BETWEEN 1 AND 1000),
    organization_id uuid          NOT NULL,
    account_id      uuid          NOT NULL,
    customer_id     uuid,
    supplier_id     uuid,
    description     text CHECK (description IS NULL OR length(btrim(description)) BETWEEN 1 AND 500),
    -- Tax code of the line (phase 3 links it to the governed tax codes).
    tax_code        text CHECK (tax_code IS NULL OR tax_code ~ '^[A-Z0-9][A-Z0-9_-]{0,19}$'),
    -- When a receivable or payable debit falls due (ageing).
    due_date        date,
    debit           numeric       NOT NULL DEFAULT 0,
    credit          numeric       NOT NULL DEFAULT 0,
    PRIMARY KEY (entry_id, line_no),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, entry_id) REFERENCES finance_entries (organization_id, id),
    FOREIGN KEY (organization_id, account_id) REFERENCES finance_accounts (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, supplier_id) REFERENCES suppliers (organization_id, id),
    CONSTRAINT finance_lines_one_side
        CHECK (debit >= 0 AND credit >= 0 AND (debit = 0) <> (credit = 0)),
    CONSTRAINT finance_lines_cents
        CHECK (scale(debit) <= 2 AND scale(credit) <= 2 AND debit < 1e12 AND credit < 1e12),
    CONSTRAINT finance_lines_one_partner CHECK (customer_id IS NULL OR supplier_id IS NULL)
);

CREATE INDEX finance_lines_account_idx ON finance_lines (organization_id, account_id);
CREATE INDEX finance_lines_customer_idx ON finance_lines (organization_id, customer_id)
    WHERE customer_id IS NOT NULL;
CREATE INDEX finance_lines_supplier_idx ON finance_lines (organization_id, supplier_id)
    WHERE supplier_id IS NOT NULL;

CREATE FUNCTION open_finance_line() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF current_setting('medina.open_finance_entry', true) IS DISTINCT FROM NEW.entry_id::text THEN
        RAISE EXCEPTION 'lines are added only with their entry'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'finance_lines_with_entry';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER finance_lines_open BEFORE INSERT ON finance_lines
    FOR EACH ROW EXECUTE FUNCTION open_finance_line();

-- ---------------------------------------------------------------------------
-- Open items: the balance due of each receivable and payable line, kept by the database.
-- Phase 1.3 (matching) lowers it; nothing else writes it.
-- ---------------------------------------------------------------------------

CREATE TABLE finance_open_items (
    line_id         uuid          PRIMARY KEY,
    organization_id uuid          NOT NULL,
    account_id      uuid          NOT NULL,
    customer_id     uuid,
    supplier_id     uuid,
    -- The line's side: a debit (an invoice, a bill payment) or a credit (a payment, a bill).
    side            text          NOT NULL CHECK (side IN ('debit', 'credit')),
    amount          numeric       NOT NULL CHECK (amount > 0 AND scale(amount) <= 2),
    balance_due     numeric       NOT NULL CHECK (scale(balance_due) <= 2),
    entry_date      date          NOT NULL,
    due_date        date,
    updated_at      timestamptz   NOT NULL DEFAULT now(),
    UNIQUE (organization_id, line_id),
    FOREIGN KEY (organization_id, line_id) REFERENCES finance_lines (organization_id, id),
    CONSTRAINT finance_open_items_within CHECK (balance_due >= 0 AND balance_due <= amount),
    CONSTRAINT finance_open_items_partner CHECK ((customer_id IS NULL) <> (supplier_id IS NULL))
);

CREATE INDEX finance_open_items_customer_idx ON finance_open_items (organization_id, customer_id, entry_date)
    WHERE customer_id IS NOT NULL AND balance_due > 0;
CREATE INDEX finance_open_items_supplier_idx ON finance_open_items (organization_id, supplier_id, entry_date)
    WHERE supplier_id IS NOT NULL AND balance_due > 0;

CREATE FUNCTION open_finance_item() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    acct finance_account_kind;
    posted date;
BEGIN
    SELECT kind INTO acct FROM finance_accounts WHERE id = NEW.account_id;
    -- A line missing its customer or supplier gets no item; the commit check refuses it.
    IF acct IN ('receivable', 'payable') AND (NEW.customer_id IS NOT NULL OR NEW.supplier_id IS NOT NULL) THEN
        SELECT entry_date INTO posted FROM finance_entries WHERE id = NEW.entry_id;
        INSERT INTO finance_open_items (line_id, organization_id, account_id, customer_id, supplier_id,
                                        side, amount, balance_due, entry_date, due_date)
        VALUES (NEW.id, NEW.organization_id, NEW.account_id, NEW.customer_id, NEW.supplier_id,
                CASE WHEN NEW.debit > 0 THEN 'debit' ELSE 'credit' END,
                NEW.debit + NEW.credit, NEW.debit + NEW.credit, posted, NEW.due_date);
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER finance_lines_open_item AFTER INSERT ON finance_lines
    FOR EACH ROW EXECUTE FUNCTION open_finance_item();

-- ---------------------------------------------------------------------------
-- Posted history is fixed; open items change only from inside the ledger's own triggers.
-- ---------------------------------------------------------------------------

CREATE FUNCTION guard_finance_ledger() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION '% is posted history and is never changed', TG_TABLE_NAME
        USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'finance_ledger_fixed';
END;
$$;

CREATE TRIGGER finance_entries_fixed BEFORE UPDATE OR DELETE ON finance_entries
    FOR EACH ROW EXECUTE FUNCTION guard_finance_ledger();
CREATE TRIGGER finance_entries_not_truncated BEFORE TRUNCATE ON finance_entries
    FOR EACH STATEMENT EXECUTE FUNCTION guard_finance_ledger();
CREATE TRIGGER finance_lines_fixed BEFORE UPDATE OR DELETE ON finance_lines
    FOR EACH ROW EXECUTE FUNCTION guard_finance_ledger();
CREATE TRIGGER finance_lines_not_truncated BEFORE TRUNCATE ON finance_lines
    FOR EACH STATEMENT EXECUTE FUNCTION guard_finance_ledger();

CREATE FUNCTION guard_finance_open_items() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF pg_trigger_depth() < 2 THEN
        RAISE EXCEPTION 'open items change only through postings and matches'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'finance_open_items_projection';
    END IF;
    IF TG_OP = 'DELETE' THEN
        RETURN OLD;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER finance_open_items_through_ledger BEFORE INSERT OR UPDATE OR DELETE ON finance_open_items
    FOR EACH ROW EXECUTE FUNCTION guard_finance_open_items();
CREATE TRIGGER finance_open_items_not_truncated BEFORE TRUNCATE ON finance_open_items
    FOR EACH STATEMENT EXECUTE FUNCTION guard_finance_ledger();

-- ---------------------------------------------------------------------------
-- Posting rules, checked when the transaction commits.
-- ---------------------------------------------------------------------------

CREATE FUNCTION check_finance_entry() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    broken text;
    debits numeric;
    credits numeric;
BEGIN
    SELECT coalesce(sum(debit), 0), coalesce(sum(credit), 0) INTO debits, credits
    FROM finance_lines WHERE entry_id = NEW.id;
    IF (SELECT count(*) FROM finance_lines WHERE entry_id = NEW.id) < 2 THEN
        broken := 'an entry has at least two lines';
    ELSIF debits <> credits THEN
        broken := format('not balanced: debits %s, credits %s', debits, credits);
    ELSIF EXISTS (
            SELECT 1 FROM finance_lines l JOIN finance_accounts a ON a.id = l.account_id
            WHERE l.entry_id = NEW.id AND NOT a.active) THEN
        broken := 'an entry posts only to active accounts';
    ELSIF EXISTS (
            SELECT 1 FROM finance_lines l JOIN finance_accounts a ON a.id = l.account_id
            WHERE l.entry_id = NEW.id
            AND ((a.kind = 'receivable' AND (l.customer_id IS NULL OR l.supplier_id IS NOT NULL))
              OR (a.kind = 'payable' AND (l.supplier_id IS NULL OR l.customer_id IS NOT NULL)))) THEN
        broken := 'a receivable line names a customer and a payable line names a supplier';
    ELSIF NEW.reverses_entry_id IS NOT NULL AND EXISTS (
            SELECT 1 FROM finance_entries WHERE id = NEW.reverses_entry_id AND reverses_entry_id IS NOT NULL) THEN
        broken := 'a reversal is not reversed';
    ELSIF NEW.reverses_entry_id IS NOT NULL AND EXISTS (
            (SELECT account_id, customer_id, supplier_id, credit, debit FROM finance_lines
             WHERE entry_id = NEW.reverses_entry_id
             EXCEPT ALL
             SELECT account_id, customer_id, supplier_id, debit, credit FROM finance_lines
             WHERE entry_id = NEW.id)
            UNION ALL
            (SELECT account_id, customer_id, supplier_id, debit, credit FROM finance_lines
             WHERE entry_id = NEW.id
             EXCEPT ALL
             SELECT account_id, customer_id, supplier_id, credit, debit FROM finance_lines
             WHERE entry_id = NEW.reverses_entry_id)) THEN
        broken := 'a reversal mirrors every line of the entry it reverses';
    END IF;
    IF broken IS NOT NULL THEN
        RAISE EXCEPTION '%', broken
            USING ERRCODE = 'check_violation', CONSTRAINT = 'finance_entries_rules';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER finance_entries_rules AFTER INSERT ON finance_entries
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION check_finance_entry();

-- ---------------------------------------------------------------------------
-- Default accounts and journals (sample codes, mapped to the package in A3).
-- ---------------------------------------------------------------------------

CREATE FUNCTION seed_finance_defaults(org uuid) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO finance_accounts (id, organization_id, code, name, kind) VALUES
        (gen_random_uuid(), org, '1100', 'Receivables control', 'receivable'),
        (gen_random_uuid(), org, '1150', 'VAT withheld by customers', 'tax'),
        (gen_random_uuid(), org, '1010', 'M-Pesa', 'mpesa'),
        (gen_random_uuid(), org, '1020', 'Bank', 'bank'),
        (gen_random_uuid(), org, '1300', 'VAT input', 'tax'),
        (gen_random_uuid(), org, '2100', 'Payables control', 'payable'),
        (gen_random_uuid(), org, '2200', 'VAT output', 'tax'),
        (gen_random_uuid(), org, '3900', 'Opening balances', 'equity'),
        (gen_random_uuid(), org, '4000', 'Sales, standard-rated', 'revenue'),
        (gen_random_uuid(), org, '4010', 'Sales, zero-rated', 'revenue'),
        (gen_random_uuid(), org, '4020', 'Sales, exempt', 'revenue'),
        (gen_random_uuid(), org, '5000', 'Purchases (goods received)', 'expense'),
        (gen_random_uuid(), org, '5100', 'Purchase price variance', 'expense'),
        (gen_random_uuid(), org, '6100', 'Bad debts', 'expense'),
        (gen_random_uuid(), org, '6200', 'Bank charges', 'expense'),
        (gen_random_uuid(), org, '6900', 'Rounding', 'expense')
    ON CONFLICT (organization_id, code) DO NOTHING;
    INSERT INTO finance_journals (id, organization_id, code, name, kind, default_account_id)
    SELECT gen_random_uuid(), org, j.code, j.name, j.kind::finance_journal_kind,
           (SELECT id FROM finance_accounts WHERE organization_id = org AND code = j.account)
    FROM (VALUES ('SAL', 'Sales', 'sale', NULL),
                 ('PUR', 'Purchases', 'purchase', NULL),
                 ('MPESA', 'M-Pesa', 'mpesa', '1010'),
                 ('BANK', 'Bank', 'bank', '1020'),
                 ('ADJ', 'Adjustments', 'adjustment', NULL)) AS j (code, name, kind, account)
    ON CONFLICT (organization_id, code) DO NOTHING;
    PERFORM seed_finance_cash(org, b.id) FROM branches b WHERE b.organization_id = org;
END;
$$;

-- A till per branch: a cash account and its journal.
CREATE FUNCTION seed_finance_cash(org uuid, branch uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE
    site_code text;
    site_name text;
    account uuid;
BEGIN
    SELECT code, name INTO site_code, site_name FROM branches WHERE id = branch;
    INSERT INTO finance_accounts (id, organization_id, code, name, kind, branch_id)
    VALUES (gen_random_uuid(), org, '1030-' || site_code, 'Cash: ' || site_name, 'cash', branch)
    ON CONFLICT (organization_id, code) DO NOTHING;
    SELECT id INTO account FROM finance_accounts WHERE organization_id = org AND code = '1030-' || site_code;
    INSERT INTO finance_journals (id, organization_id, code, name, kind, default_account_id, branch_id)
    VALUES (gen_random_uuid(), org, 'CASH-' || site_code, 'Cash: ' || site_name, 'cash', account, branch)
    ON CONFLICT (organization_id, code) DO NOTHING;
END;
$$;

CREATE FUNCTION seed_finance_for_new_organization() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM seed_finance_defaults(NEW.id);
    RETURN NEW;
END;
$$;

CREATE TRIGGER organizations_seed_finance AFTER INSERT ON organizations
    FOR EACH ROW EXECUTE FUNCTION seed_finance_for_new_organization();

CREATE FUNCTION seed_finance_for_new_branch() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM seed_finance_cash(NEW.organization_id, NEW.id);
    RETURN NEW;
END;
$$;

CREATE TRIGGER branches_seed_finance AFTER INSERT ON branches
    FOR EACH ROW EXECUTE FUNCTION seed_finance_for_new_branch();

SELECT seed_finance_defaults(id) FROM organizations;
