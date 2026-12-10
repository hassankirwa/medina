-- Finance governed settings (plan `finance` phase 3; ADR 0007, ADR 0015): Medina's accounts
-- mapped to the accounting package's codes (A3) and tax codes with dated rates (A4). Proposed
-- with finance.manage, decided with finance.approve, read with finance.read too (application).
-- No value is approved here: rates wait for the accountant (BD-05).
--
-- Another migration that widens this check must keep every key listed here.
ALTER TABLE setting_proposals DROP CONSTRAINT setting_proposals_key_check;
ALTER TABLE setting_proposals ADD CONSTRAINT setting_proposals_key_check
    CHECK (key IN ('pricing', 'finance_accounts', 'finance_tax'));
