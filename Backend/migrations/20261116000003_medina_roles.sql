-- Medina's team structure (BD-25, product owner, 16 Nov 2026).
-- Main and every branch use the same roles; where a role applies is set by branch grants.
--
--   Telesales team  -> telesales_agent      (existing)
--   Normal sales    -> sales_clerk          (new: counter / walk-in sales)
--   Procurement     -> procurement_officer  (existing)
--   Finance team    -> finance_officer      (replaces accounts_user)
--   Warehouse team  -> warehouse_operator   (existing)
--   Receiving       -> receiving_clerk      (new: records what arrived)
--   Verification    -> receiving_verifier   (new: checks goods vs PO vs invoice, releases)
--   Head of branch  -> branch_manager       (new: approvals at their branch)
--   Director        -> director             (new: organization-wide approvals)
--
-- Proposing and approving are split (maker-checker): the person who records or requests
-- is never the role that approves it. Further roles will be added as Medina supplies them.

INSERT INTO permissions (code, scope, description) VALUES
    ('procurement.po.read', 'organization', 'View purchase orders and supplier terms');

-- Finance replaces the placeholder "accounts user" role; move any holders across.
INSERT INTO roles (code, name, description) VALUES
    ('finance_officer', 'Finance officer', 'Customer and supplier accounts, payments, statements, pricing rules');
UPDATE membership_roles SET role_code = 'finance_officer' WHERE role_code = 'accounts_user';
DELETE FROM role_permissions WHERE role_code = 'accounts_user';
DELETE FROM roles WHERE code = 'accounts_user';

INSERT INTO roles (code, name, description) VALUES
    ('sales_clerk',        'Sales clerk',        'Counter and walk-in sales at their branch'),
    ('receiving_clerk',    'Receiving clerk',    'Records goods that arrived: quantities, batches, expiry, condition'),
    ('receiving_verifier', 'Receiving verifier', 'Checks receipts against purchase order and supplier invoice; releases or holds stock'),
    ('branch_manager',     'Head of branch',     'Runs a branch (or main): approves its counts, adjustments, transfers and sales exceptions'),
    ('director',           'Director',           'Overall head: organization-wide approvals and read access to every branch');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('finance_officer', 'catalogue.read'),
    ('finance_officer', 'customers.read'),
    ('finance_officer', 'accounts.read'),
    ('finance_officer', 'pricing.manage'),
    ('finance_officer', 'procurement.po.read'),
    ('finance_officer', 'inventory.stock.read'),

    ('sales_clerk', 'catalogue.read'),
    ('sales_clerk', 'customers.read'),
    ('sales_clerk', 'pricing.quote'),
    ('sales_clerk', 'sales.order.create'),
    ('sales_clerk', 'sales.order.confirm'),
    ('sales_clerk', 'inventory.stock.read'),
    ('sales_clerk', 'inventory.reserve'),
    ('sales_clerk', 'inventory.issue.post'),

    ('receiving_clerk', 'catalogue.read'),
    ('receiving_clerk', 'procurement.po.read'),
    ('receiving_clerk', 'inventory.stock.read'),
    ('receiving_clerk', 'inventory.receive.post'),

    ('receiving_verifier', 'catalogue.read'),
    ('receiving_verifier', 'procurement.po.read'),
    ('receiving_verifier', 'inventory.stock.read'),
    ('receiving_verifier', 'inventory.batch.read'),
    ('receiving_verifier', 'inventory.quality.release'),

    ('branch_manager', 'catalogue.read'),
    ('branch_manager', 'customers.read'),
    ('branch_manager', 'customers.manage'),
    ('branch_manager', 'pricing.quote'),
    ('branch_manager', 'pricing.override'),
    ('branch_manager', 'sales.order.create'),
    ('branch_manager', 'sales.order.confirm'),
    ('branch_manager', 'sales.order.approve_exception'),
    ('branch_manager', 'sales.callback.manage'),
    ('branch_manager', 'inventory.stock.read'),
    ('branch_manager', 'inventory.batch.read'),
    ('branch_manager', 'inventory.count.post'),
    ('branch_manager', 'inventory.count.approve'),
    ('branch_manager', 'inventory.adjust.post'),
    ('branch_manager', 'inventory.writeoff.post'),
    ('branch_manager', 'transfers.request'),
    ('branch_manager', 'transfers.approve'),
    ('branch_manager', 'transfers.receive'),

    ('director', 'catalogue.read'),
    ('director', 'customers.read'),
    ('director', 'accounts.read'),
    ('director', 'audit.read'),
    ('director', 'identity.user.read'),
    ('director', 'procurement.po.read'),
    ('director', 'procurement.po.approve'),
    ('director', 'planning.suggestion.approve'),
    ('director', 'imports.commit'),
    ('director', 'inventory.stock.read'),
    ('director', 'inventory.batch.read'),
    ('director', 'inventory.count.approve'),
    ('director', 'transfers.approve'),

    -- Existing roles that need to read purchase orders.
    ('procurement_officer', 'procurement.po.read'),
    ('stock_planner', 'procurement.po.read'),
    ('auditor', 'procurement.po.read');
