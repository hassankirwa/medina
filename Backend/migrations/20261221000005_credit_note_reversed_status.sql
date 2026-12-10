-- Finance phase 7 review fixes: a posted credit note whose own entry is reversed is marked
-- `reversed` (its quantity, net and VAT stop counting against the invoice line). The value is
-- added on its own: `ALTER TYPE ... ADD VALUE` can't share a transaction with its first use.
ALTER TYPE credit_note_status ADD VALUE IF NOT EXISTS 'reversed';
