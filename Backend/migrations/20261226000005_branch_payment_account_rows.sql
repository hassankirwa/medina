-- Branch payment accounts set per branch (owner, 24 Dec 2026, replacing the governed setting
-- of migration 20261226000004 for the numbers).
--
-- * Every selling branch starts with a dummy Safaricom till and a dummy Gulf account
--   (`DEMO-…`), so payments work from day one; Nairobi's Gulf account is the owner's real
--   `0900364801` under paybill 985050. The main warehouse sells nothing and has none.
-- * The branch's head or manager (`finance.payment_accounts.manage`, per branch) sets the real
--   numbers, with a reason. Every change is kept in `branch_payment_account_history` and the
--   audit log (application). A row is never deleted: close it with `active = false`.
-- * A number is never used by two branches: money would go to the wrong branch.
-- * The governed key `branch_payment_accounts` stays allowed by the proposals check but is no
--   longer used.

INSERT INTO permissions (code, scope, description) VALUES
    ('finance.payment_accounts.manage', 'branch',
     'Set the branch''s own M-Pesa till and Gulf account numbers');

-- The super administrator receives it through the trigger of migration 20261205000001.
INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('branch_manager', 'finance.payment_accounts.manage');

CREATE TABLE branch_payment_accounts (
    organization_id uuid        NOT NULL,
    branch_id       uuid        NOT NULL,
    kind            text        NOT NULL CHECK (kind IN ('mpesa_till', 'gulf_bank')),
    label           text        NOT NULL CHECK (length(btrim(label)) BETWEEN 1 AND 80),
    number          text        NOT NULL,
    paybill         text,
    active          boolean     NOT NULL DEFAULT true,
    start_date      date        NOT NULL,
    version         integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    updated_by      uuid        REFERENCES users (id),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, branch_id, kind),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT branch_payment_accounts_number CHECK (
        number ~ '^DEMO[A-Z0-9-]{0,26}$'
        OR (kind = 'mpesa_till' AND number ~ '^[0-9]{5,7}$')
        OR (kind = 'gulf_bank' AND number ~ '^[0-9]{6,20}$')),
    CONSTRAINT branch_payment_accounts_paybill CHECK (
        (kind = 'mpesa_till' AND paybill IS NULL)
        OR (kind = 'gulf_bank' AND paybill ~ '^[0-9]{5,7}$')),
    CONSTRAINT branch_payment_accounts_number_once UNIQUE (organization_id, kind, number)
);

CREATE TRIGGER branch_payment_accounts_no_delete BEFORE DELETE ON branch_payment_accounts
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TABLE branch_payment_account_history (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    branch_id       uuid        NOT NULL,
    kind            text        NOT NULL,
    field           text        NOT NULL CHECK (field IN ('label', 'number', 'active', 'start_date')),
    old_value       text,
    new_value       text,
    reason          text        NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    changed_by      uuid        NOT NULL REFERENCES users (id),
    changed_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, branch_id, kind)
        REFERENCES branch_payment_accounts (organization_id, branch_id, kind)
);

CREATE INDEX branch_payment_account_history_branch
    ON branch_payment_account_history (organization_id, branch_id, changed_at DESC);

CREATE TRIGGER branch_payment_account_history_no_update BEFORE UPDATE OR DELETE
    ON branch_payment_account_history
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- A selling branch's dummy till and Gulf account (Nairobi's Gulf account is real).
CREATE FUNCTION seed_branch_payment_accounts(org uuid, branch uuid) RETURNS void
    LANGUAGE plpgsql AS $$
DECLARE
    site_code text;
    site_name text;
    site_kind text;
    tag text;
BEGIN
    SELECT code, name, kind::text INTO site_code, site_name, site_kind
    FROM branches WHERE id = branch;
    IF site_kind <> 'branch' THEN
        RETURN;
    END IF;
    tag := left(upper(site_code), 20);
    INSERT INTO branch_payment_accounts
        (organization_id, branch_id, kind, label, number, paybill, start_date)
    VALUES
        (org, branch, 'mpesa_till', site_name || ' till', 'DEMO-TILL-' || tag, NULL, DATE '2020-01-01'),
        (org, branch, 'gulf_bank', site_name || ' Gulf account',
         CASE WHEN site_code = 'NAIROBI' THEN '0900364801' ELSE 'DEMO-GULF-' || tag END,
         '985050', DATE '2020-01-01')
    ON CONFLICT DO NOTHING;
END;
$$;

CREATE OR REPLACE FUNCTION seed_finance_for_new_branch() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM seed_finance_cash(NEW.organization_id, NEW.id);
    PERFORM seed_finance_branch_money(NEW.organization_id, NEW.id);
    PERFORM seed_branch_payment_accounts(NEW.organization_id, NEW.id);
    RETURN NEW;
END;
$$;

SELECT seed_branch_payment_accounts(b.organization_id, b.id) FROM branches b;
