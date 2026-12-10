-- A planned delivery run can be cancelled (review fix, plan sales-delivery): its stops are
-- released so their orders can join another run. Added alone: ALTER TYPE ... ADD VALUE cannot
-- be used in the transaction that adds it.
ALTER TYPE delivery_run_status ADD VALUE IF NOT EXISTS 'cancelled';
