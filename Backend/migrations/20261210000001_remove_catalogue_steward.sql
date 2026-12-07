-- No catalogue steward role (BD-46, product owner, 2026-12-07).
--
-- Medina works with its own roles (admin, sales, warehouse, head of branch...), so the
-- catalogue work moves to them:
--   drafting products, SKUs and packaging, and staging import files
--     -> procurement_officer, warehouse_operator, branch_manager
--   approving catalogue records and imports
--     -> branch_manager
-- The super administrator already holds every permission. The record-level four-eyes
-- rule (ADR 0009) is unchanged: nobody approves a record they drafted, edited or
-- submitted, so a head of branch never approves their own draft.

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('procurement_officer', 'catalogue.draft'),
    ('procurement_officer', 'imports.stage'),
    ('warehouse_operator',  'catalogue.draft'),
    ('warehouse_operator',  'imports.stage'),
    ('branch_manager',      'catalogue.draft'),
    ('branch_manager',      'imports.stage'),
    ('branch_manager',      'catalogue.approve'),
    ('branch_manager',      'imports.approve')
ON CONFLICT DO NOTHING;

-- Holders of the old role: the administrators did the stewardship (BD-38), and the
-- administrator is now the overall manager (BD-40), so an administrator becomes a super
-- administrator. Anyone else keeps drafting as a procurement officer; approving needs a
-- head-of-branch or super-administrator grant given on purpose.
INSERT INTO membership_roles (organization_id, membership_id, role_code)
SELECT s.organization_id, s.membership_id,
       CASE WHEN EXISTS (
                SELECT 1 FROM membership_roles a
                WHERE a.membership_id = s.membership_id AND a.role_code = 'system_admin'
            ) THEN 'super_admin' ELSE 'procurement_officer' END
FROM membership_roles s
WHERE s.role_code = 'catalogue_steward'
ON CONFLICT DO NOTHING;

DELETE FROM membership_roles WHERE role_code = 'catalogue_steward';
DELETE FROM role_permissions WHERE role_code = 'catalogue_steward';
DELETE FROM roles WHERE code = 'catalogue_steward';
