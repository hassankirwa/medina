-- Finance F6, plan `finance-revision` section 8: a statement line that shows a refund to a
-- customer leaving a till or a bank account. New enum values are committed in their own
-- migration before anything uses them.

ALTER TYPE statement_line_status ADD VALUE 'refund';
