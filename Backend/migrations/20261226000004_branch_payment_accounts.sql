-- Branch payment accounts (plan `finance-revision` F1, sections 5.3 and 5.4).
--
-- * M-Pesa and bank accounts and journals may now name a branch (they could only be cash's).
--   A cash account or journal still must; other kinds still must not.
-- * Every branch gets its own M-Pesa till account and journal (`1010-<code>`, `TILL-<code>`)
--   and its own Gulf account and journal (`1020-<code>`, `GULF-<code>`), now and when a branch
--   is created. They take a customer's money only while the approved setting
--   `branch_payment_accounts` gives that branch a till or Gulf number (application).
-- * The company-wide `MPESA` and `BANK` journals stay as history and for paying suppliers.
--   Customer payments no longer go into them (application). Journals are never edited, so
--   nothing is converted.
-- * The governed setting `branch_payment_accounts`: finance proposes, a second person
--   approves. Nothing is approved here.

ALTER TABLE finance_accounts DROP CONSTRAINT finance_accounts_cash_branch;
ALTER TABLE finance_accounts ADD CONSTRAINT finance_accounts_cash_branch CHECK (
    (kind <> 'cash' OR branch_id IS NOT NULL)
    AND (branch_id IS NULL OR kind IN ('cash', 'mpesa', 'bank')));

ALTER TABLE finance_journals DROP CONSTRAINT finance_journals_cash_branch;
ALTER TABLE finance_journals ADD CONSTRAINT finance_journals_cash_branch CHECK (
    (kind <> 'cash' OR branch_id IS NOT NULL)
    AND (branch_id IS NULL OR kind IN ('cash', 'mpesa', 'bank')));

-- Another migration that widens this check must keep every key listed here.
ALTER TABLE setting_proposals DROP CONSTRAINT setting_proposals_key_check;
ALTER TABLE setting_proposals ADD CONSTRAINT setting_proposals_key_check
    CHECK (key IN ('pricing', 'finance_accounts', 'finance_tax', 'finance_invoicing',
                   'organization_documents', 'finance_credit_control',
                   'branch_payment_accounts'));

-- A branch's M-Pesa till and Gulf account, each a money account with its journal.
CREATE FUNCTION seed_finance_branch_money(org uuid, branch uuid) RETURNS void
    LANGUAGE plpgsql AS $$
DECLARE
    site_code text;
    site_name text;
    till uuid;
    gulf uuid;
BEGIN
    SELECT code, name INTO site_code, site_name FROM branches WHERE id = branch;
    INSERT INTO finance_accounts (id, organization_id, code, name, kind, branch_id) VALUES
        (gen_random_uuid(), org, '1010-' || site_code, 'M-Pesa till: ' || site_name, 'mpesa', branch),
        (gen_random_uuid(), org, '1020-' || site_code, 'Gulf account: ' || site_name, 'bank', branch)
    ON CONFLICT (organization_id, code) DO NOTHING;
    SELECT id INTO till FROM finance_accounts WHERE organization_id = org AND code = '1010-' || site_code;
    SELECT id INTO gulf FROM finance_accounts WHERE organization_id = org AND code = '1020-' || site_code;
    INSERT INTO finance_journals (id, organization_id, code, name, kind, default_account_id, branch_id)
    VALUES
        (gen_random_uuid(), org, 'TILL-' || site_code, 'M-Pesa till: ' || site_name, 'mpesa', till, branch),
        (gen_random_uuid(), org, 'GULF-' || site_code, 'Gulf account: ' || site_name, 'bank', gulf, branch)
    ON CONFLICT (organization_id, code) DO NOTHING;
END;
$$;

CREATE OR REPLACE FUNCTION seed_finance_for_new_branch() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM seed_finance_cash(NEW.organization_id, NEW.id);
    PERFORM seed_finance_branch_money(NEW.organization_id, NEW.id);
    RETURN NEW;
END;
$$;

SELECT seed_finance_branch_money(b.organization_id, b.id) FROM branches b;
