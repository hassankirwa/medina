-- Plan `finance` phase 7.8: the organization's document details (registered address, phone,
-- email, website, optional logo) printed on branded documents only (BD-58). A governed setting
-- like the finance ones: proposed with finance.manage, approved with finance.approve.
ALTER TABLE setting_proposals DROP CONSTRAINT setting_proposals_key_check;
ALTER TABLE setting_proposals ADD CONSTRAINT setting_proposals_key_check
    CHECK (key IN ('pricing', 'finance_accounts', 'finance_tax', 'finance_invoicing',
                   'organization_documents'));
