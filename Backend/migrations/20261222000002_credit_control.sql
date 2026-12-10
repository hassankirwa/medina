-- Finance phase 8.2-8.3 (plan `finance`, rules 3-4; gate Q1, Q4): the governed setting
-- `finance_credit_control` and the rules' state per customer.
--
-- * The setting holds every threshold (rule modes off | warn | hold, exempt customers, the
--   daily run time, the grace after a person's release, write-off VAT, the suggested limit).
--   Nothing runs until the director approves a value.
-- * `credit_rule_states`: what the last run found for each customer (holds, warnings, findings
--   waived by the grace, exempt), for the credit profile (F10b). `hold_keys` are the facts
--   behind the rules' latest hold: after a person releases it, only a fact not among them holds
--   again within `release_grace_days` (Q1). Written only by the credit rules job; a rerun on
--   the same day changes nothing.

ALTER TABLE setting_proposals DROP CONSTRAINT setting_proposals_key_check;
ALTER TABLE setting_proposals ADD CONSTRAINT setting_proposals_key_check
    CHECK (key IN ('pricing', 'finance_accounts', 'finance_tax', 'finance_invoicing',
                   'organization_documents', 'finance_credit_control'));

CREATE TABLE credit_rule_states (
    organization_id uuid        NOT NULL,
    customer_id     uuid        NOT NULL,
    -- The day the rules looked at.
    as_of           date        NOT NULL,
    evaluated_at    timestamptz NOT NULL DEFAULT now(),
    exempt          boolean     NOT NULL DEFAULT false,
    -- Findings: [{rule, mode, key, text}].
    holds           jsonb       NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(holds) = 'array'),
    warnings        jsonb       NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(warnings) = 'array'),
    waived          jsonb       NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(waived) = 'array'),
    hold_keys       text[]      NOT NULL DEFAULT '{}',
    PRIMARY KEY (organization_id, customer_id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id)
);

-- Bounced cheques of a customer, newest first (the bounced-cheque rule).
CREATE INDEX customer_payments_bounced_idx
    ON customer_payments (organization_id, customer_id, reversed_at DESC)
    WHERE method = 'cheque' AND reversed_at IS NOT NULL;
