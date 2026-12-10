-- Integration of the sales stack (rule 9 with delivery, G11) and the finance sub-ledger (ADR 0017).
--
-- Delivered value leaves "open orders" once a balance covers it. A recorded balance (upload or
-- manual entry, BD-48) covers deliveries on or before its as-of date. A customer whose balance
-- comes from the ledger (entries on a receivable account, finance phase 5.4) has no recorded
-- balance that can cover a delivery: the delivered value stays counted until it is invoiced.
-- Finance phase 7 (invoices from deliveries) replaces this with the invoice itself.

CREATE OR REPLACE FUNCTION customer_open_orders_except(org uuid, customer uuid, except_order uuid)
RETURNS numeric LANGUAGE sql STABLE AS $$
    SELECT (
        COALESCE((
            SELECT sum((l.quantity - l.cancelled_quantity - l.delivered_quantity) * l.unit_price)
            FROM sales_orders o JOIN sales_order_lines l ON l.order_id = o.id
            WHERE o.organization_id = org AND o.customer_id = customer
              AND o.status NOT IN ('draft', 'cancelled')
              AND (except_order IS NULL OR o.id <> except_order)), 0)
        + COALESCE((
            SELECT sum(d.quantity * l.unit_price)
            FROM sales_deliveries d
            JOIN sales_orders o ON o.id = d.order_id
            JOIN sales_order_lines l ON l.order_id = d.order_id AND l.line_no = d.line_no
            WHERE o.organization_id = org AND o.customer_id = customer
              AND (except_order IS NULL OR o.id <> except_order)
              AND (
                  EXISTS (
                      SELECT 1 FROM finance_open_items oi
                      JOIN finance_accounts a ON a.id = oi.account_id
                          AND a.kind::text = 'receivable'
                      WHERE oi.organization_id = org AND oi.customer_id = customer)
                  OR NOT EXISTS (
                      SELECT 1 FROM customer_balances b
                      WHERE b.organization_id = org AND b.customer_id = customer
                        AND b.as_of >= d.delivered_on))), 0)
    )::numeric(16,2)
$$;
