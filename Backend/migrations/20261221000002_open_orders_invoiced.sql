-- Finance phase 7.3 (plan `finance`, rule 9, gate Q3): credit used = ledger balance + orders
-- not yet invoiced, valued with VAT. Replaces the interim of `20261220000011` ("delivered
-- value stays in open orders until it is invoiced"): a delivery now leaves open orders when
-- an issued invoice carries it, the moment its gross reaches the ledger.
--
-- * Not yet delivered: what is left of every live order line, with VAT at the line's tax code
--   (the product's override, else the default) and today's rate (Nairobi).
-- * Delivered, not on an issued invoice (no line, a draft, a cancelled draft or a reversed
--   invoice): the delivery with VAT at its own date's rate, the tax point the invoice will
--   use. A customer not on the ledger keeps G11: a recorded balance dated on or after the
--   delivery already holds it.
-- * VAT rounds per line to cents, half away from zero, as invoices do by default. While no
--   tax or invoicing settings are approved the rate is 0 and the figures are as before.

-- The VAT percent a sale of `product` pays on `on_date`, from the approved settings; 0 when
-- none are approved, for an exempt code or before the code's first rate.
CREATE FUNCTION finance_sales_vat_rate(org uuid, product uuid, on_date date)
RETURNS numeric LANGUAGE sql STABLE AS $$
    WITH invoicing AS (
        SELECT value FROM setting_proposals
        WHERE organization_id = org AND key = 'finance_invoicing' AND status = 'approved'
        ORDER BY effective_from DESC, number DESC LIMIT 1
    ), tax AS (
        SELECT value FROM setting_proposals
        WHERE organization_id = org AND key = 'finance_tax' AND status = 'approved'
        ORDER BY effective_from DESC, number DESC LIMIT 1
    ), code AS (
        SELECT COALESCE(
            (SELECT p ->> 'tax_code' FROM invoicing, jsonb_array_elements(invoicing.value -> 'products') p
             WHERE p ->> 'product_id' = product::text LIMIT 1),
            (SELECT value ->> 'default_tax_code' FROM invoicing)) AS code
    )
    SELECT COALESCE((
        SELECT (r ->> 'rate')::numeric
        FROM tax, code, jsonb_array_elements(tax.value -> 'codes') c,
             jsonb_array_elements(c -> 'rates') r
        WHERE c ->> 'code' = code.code AND c ->> 'kind' IN ('vat_standard', 'vat_zero')
          AND (r ->> 'valid_from')::date <= on_date
        ORDER BY (r ->> 'valid_from')::date DESC LIMIT 1), 0)
$$;

CREATE OR REPLACE FUNCTION customer_open_orders_except(org uuid, customer uuid, except_order uuid)
RETURNS numeric LANGUAGE sql STABLE AS $$
    SELECT (
        COALESCE((
            SELECT sum(x.net + round(x.net * finance_sales_vat_rate(org, s.product_id,
                                         (now() AT TIME ZONE 'Africa/Nairobi')::date) / 100, 2))
            FROM (SELECT (l.quantity - l.cancelled_quantity - l.delivered_quantity) * l.unit_price AS net,
                         l.sku_id
                  FROM sales_orders o JOIN sales_order_lines l ON l.order_id = o.id
                  WHERE o.organization_id = org AND o.customer_id = customer
                    AND o.status NOT IN ('draft', 'cancelled')
                    AND (except_order IS NULL OR o.id <> except_order)) x
            JOIN skus s ON s.id = x.sku_id
        ), 0)
        + COALESCE((
            SELECT sum(x.net + round(x.net * finance_sales_vat_rate(org, s.product_id, x.delivered_on) / 100, 2))
            FROM (SELECT d.quantity * l.unit_price AS net, l.sku_id, d.delivered_on
                  FROM sales_deliveries d
                  JOIN sales_orders o ON o.id = d.order_id
                  JOIN sales_order_lines l ON l.order_id = d.order_id AND l.line_no = d.line_no
                  WHERE o.organization_id = org AND o.customer_id = customer
                    AND (except_order IS NULL OR o.id <> except_order)
                    AND NOT EXISTS (
                        SELECT 1 FROM sales_invoice_lines il
                        JOIN sales_invoices i ON i.id = il.invoice_id
                        WHERE il.delivery_id = d.id AND il.released_at IS NULL
                          AND i.status = 'issued')
                    AND (EXISTS (SELECT 1 FROM finance_open_items oi
                                 JOIN finance_accounts a ON a.id = oi.account_id
                                                        AND a.kind::text = 'receivable'
                                 WHERE oi.organization_id = org AND oi.customer_id = customer)
                         OR NOT EXISTS (SELECT 1 FROM customer_balances b
                                        WHERE b.organization_id = org AND b.customer_id = customer
                                          AND b.as_of >= d.delivered_on))) x
            JOIN skus s ON s.id = x.sku_id
        ), 0)
    )::numeric(16,2)
$$;
