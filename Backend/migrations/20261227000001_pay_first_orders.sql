-- Pay-first customers (walkthrough 2026-12-19): an order of a customer on cash terms waits
-- until finance confirms it is paid in full. It is one more exception kind on the order, so
-- stock is held and nothing reaches the warehouse until finance decides it.
-- ADD VALUE commits with the migration; nothing here uses the new value.

ALTER TYPE sales_order_exception_kind ADD VALUE 'payment';
