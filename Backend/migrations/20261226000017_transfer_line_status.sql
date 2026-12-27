-- Finance F5, plan `finance-revision` section 7.3: a statement line that is one side of a
-- transfer between Medina's own accounts (cash banked, till money moved to Gulf). It is
-- explained, and never a customer's payment. New enum values are committed in their own
-- migration before anything uses them.

ALTER TYPE statement_line_status ADD VALUE 'transfer';
