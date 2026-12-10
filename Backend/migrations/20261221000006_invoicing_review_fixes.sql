-- Finance phase 7 review fixes (plan `finance`, phase 7 decision log; ADR 0017 §invoicing).
--
-- 1. Credit notes and reversal.
--    * An invoice is not reversed while it has a credit note that is neither cancelled nor
--      reversed (pending or posted): the note would credit goods that are invoiced again
--      after the reversal. Cancel the pending note, or reverse the posted note's entry, first.
--    * Reversing a posted credit note's entry marks the note `reversed`; it then no longer
--      counts against its invoice lines, and the invoice may be reversed.
--    * Per invoice line, live notes never credit more quantity, net, VAT or gross than was
--      invoiced (VAT and gross were not capped before).
-- 2. A delivery dated on or before a recorded customer balance (upload or manual entry,
--    BD-48) was billed by the old system (G11): it is never invoiced, never counted in open
--    orders, never listed as waiting to be invoiced.
-- 3. With invoice timing `per_order_complete`, a delivery of an order not yet complete is not
--    "waiting to be invoiced" yet (month end lists it for information only).

ALTER TABLE credit_notes ADD COLUMN reversed_at timestamptz;

ALTER TABLE credit_notes DROP CONSTRAINT credit_notes_posted;
ALTER TABLE credit_notes ADD CONSTRAINT credit_notes_posted CHECK (
    (status IN ('posted', 'reversed')) = (credit_date IS NOT NULL AND year IS NOT NULL
                                          AND number IS NOT NULL AND entry_id IS NOT NULL
                                          AND applied IS NOT NULL));
ALTER TABLE credit_notes DROP CONSTRAINT credit_notes_decided;
ALTER TABLE credit_notes ADD CONSTRAINT credit_notes_decided CHECK (
    (status IN ('posted', 'sent_back', 'reversed')) = (decided_by IS NOT NULL AND decided_at IS NOT NULL));
ALTER TABLE credit_notes DROP CONSTRAINT credit_notes_four_eyes;
ALTER TABLE credit_notes ADD CONSTRAINT credit_notes_four_eyes CHECK (
    status NOT IN ('posted', 'reversed') OR decided_by <> created_by);
ALTER TABLE credit_notes ADD CONSTRAINT credit_notes_reversed CHECK (
    (status = 'reversed') = (reversed_at IS NOT NULL));

-- A posted note changes only to reversed (status, reversed_at, version); a cancelled or
-- reversed note never changes; nothing is deleted.
CREATE OR REPLACE FUNCTION credit_notes_fixed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' OR OLD.status IN ('cancelled', 'reversed')
       OR (OLD.status = 'posted'
           AND (NEW.status <> 'reversed'
                OR (to_jsonb(NEW) - 'status' - 'reversed_at' - 'version')
                   IS DISTINCT FROM (to_jsonb(OLD) - 'status' - 'reversed_at' - 'version'))) THEN
        RAISE EXCEPTION 'a % credit note can''t change', OLD.status
            USING ERRCODE = 'check_violation', CONSTRAINT = 'credit_notes_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE OR REPLACE FUNCTION credit_note_lines_within() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    inv record;
    done record;
BEGIN
    SELECT quantity, net, vat, gross INTO inv
      FROM sales_invoice_lines WHERE invoice_id = NEW.invoice_id AND line_no = NEW.invoice_line_no;
    SELECT COALESCE(sum(l.quantity), 0) AS quantity, COALESCE(sum(l.net), 0) AS net,
           COALESCE(sum(l.vat), 0) AS vat, COALESCE(sum(l.gross), 0) AS gross
      INTO done
      FROM credit_note_lines l JOIN credit_notes n ON n.id = l.credit_note_id
     WHERE l.invoice_id = NEW.invoice_id AND l.invoice_line_no = NEW.invoice_line_no
       AND n.status NOT IN ('cancelled', 'reversed');
    IF done.quantity > inv.quantity OR done.net > inv.net OR done.vat > inv.vat
       OR done.gross > inv.gross THEN
        RAISE EXCEPTION 'credit notes on invoice line % pass what was invoiced', NEW.invoice_line_no
            USING ERRCODE = 'check_violation', CONSTRAINT = 'credit_note_lines_within';
    END IF;
    RETURN NULL;
END $$;

-- Reversing an issued invoice's entry: refused while a live credit note is on it; the
-- invoice row is locked first, the order raise, edit, submit and approve use.
CREATE OR REPLACE FUNCTION reverse_sales_invoice() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    inv uuid;
BEGIN
    SELECT id INTO inv FROM sales_invoices
     WHERE entry_id = NEW.reverses_entry_id AND organization_id = NEW.organization_id
       AND status = 'issued'
     FOR UPDATE;
    IF inv IS NULL THEN
        RETURN NULL;
    END IF;
    IF EXISTS (SELECT 1 FROM credit_notes
               WHERE invoice_id = inv AND status NOT IN ('cancelled', 'reversed')) THEN
        RAISE EXCEPTION 'invoice has credit notes that are not cancelled or reversed'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'sales_invoices_credit_notes';
    END IF;
    UPDATE sales_invoice_lines SET released_at = now()
     WHERE invoice_id = inv AND released_at IS NULL;
    UPDATE sales_invoices SET status = 'reversed', reversed_at = now(), version = version + 1
     WHERE id = inv;
    RETURN NULL;
END;
$$;

-- Reversing a posted credit note's entry marks the note reversed.
CREATE FUNCTION reverse_credit_note() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE credit_notes SET status = 'reversed', reversed_at = now(), version = version + 1
     WHERE entry_id = NEW.reverses_entry_id AND organization_id = NEW.organization_id
       AND status = 'posted';
    RETURN NULL;
END;
$$;

CREATE TRIGGER finance_entries_reverse_credit_note AFTER INSERT ON finance_entries
    FOR EACH ROW WHEN (NEW.reverses_entry_id IS NOT NULL)
    EXECUTE FUNCTION reverse_credit_note();

-- 2. Billed by the old system: a recorded balance dated on or after the delivery holds it.
CREATE FUNCTION sales_delivery_billed_before(org uuid, customer uuid, delivered_on date)
RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS (SELECT 1 FROM customer_balances b
                   WHERE b.organization_id = org AND b.customer_id = customer
                     AND b.as_of >= delivered_on)
$$;

-- 3. The approved invoice timing; `per_delivery` while none is approved.
CREATE FUNCTION finance_invoice_timing(org uuid) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT COALESCE((
        SELECT value ->> 'invoice_timing' FROM setting_proposals
        WHERE organization_id = org AND key = 'finance_invoicing' AND status = 'approved'
        ORDER BY effective_from DESC, number DESC LIMIT 1), 'per_delivery')
$$;

-- Nothing left to deliver on the order.
CREATE FUNCTION sales_order_complete(ord uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT NOT EXISTS (SELECT 1 FROM sales_order_lines x
                       WHERE x.order_id = ord
                         AND x.quantity - x.cancelled_quantity - x.delivered_quantity > 0)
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
                    AND NOT sales_delivery_billed_before(org, customer, d.delivered_on)) x
            JOIN skus s ON s.id = x.sku_id
        ), 0)
    )::numeric(16,2)
$$;
