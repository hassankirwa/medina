-- Finance permissions (plan `finance`, step 1.4; brief role table, user 2026-12-08).
-- Super admin receives each new permission through the existing grant trigger (BD-40). The
-- maker–checker rule (never approve what you made) is enforced per document by the application.

INSERT INTO permissions (code, scope, description) VALUES
    ('finance.read', 'organization',
     'See invoices, payments, supplier bills, journal entries, statements and ageing'),
    ('finance.manage', 'organization',
     'Record and post invoices, supplier bills, payments, matches and reversals; import statements and opening invoices'),
    ('finance.approve', 'organization',
     'Approve credit notes, write-offs, payment runs, manual adjustments, opening invoices and month-end close (never your own)'),
    ('finance.counter', 'branch',
     'Take cash and M-Pesa payments at the branch counter and print receipts'),
    ('finance.collections', 'organization',
     'Log collection calls and record promises to pay');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('finance_officer',  'finance.read'),
    ('finance_officer',  'finance.manage'),
    ('finance_officer',  'finance.collections'),
    ('director',         'finance.read'),
    ('director',         'finance.approve'),
    ('auditor',          'finance.read'),
    ('branch_manager',   'finance.counter'),
    ('sales_clerk',      'finance.counter'),
    ('telesales_agent',  'finance.collections'),
    ('sales_supervisor', 'finance.collections')
ON CONFLICT DO NOTHING;
