-- Finance phase 7.1 (plan `finance`; ADR 0017; design F1–F3): sales invoices from deliveries.
--
-- * Governed key `finance_invoicing` (default tax code, product overrides, rounding, timing,
--   eTIMS; BD-05 provisional defaults). The key check keeps every earlier key: another
--   migration that widens it must keep every key listed here.
-- * Account 4090 Sales credits (credit notes, rule 8) for every organization, now and new.
-- * `sales_invoices` and `sales_invoice_lines`: a line is one `sales_deliveries` row (rule 1),
--   at the order line's frozen price, with its tax code, kind and rate frozen (rule 5). A
--   delivery is on at most one live line: a cancelled draft or a reversed invoice releases
--   its lines, and only then can the delivery be invoiced again (rule 2).
-- * Drafts change only to issued or cancelled; an issued invoice only to reversed, by the
--   reversal of its entry (a trigger on the ledger). Nothing is deleted.

ALTER TABLE setting_proposals DROP CONSTRAINT setting_proposals_key_check;
ALTER TABLE setting_proposals ADD CONSTRAINT setting_proposals_key_check
    CHECK (key IN ('pricing', 'finance_accounts', 'finance_tax', 'finance_invoicing'));

-- ---------------------------------------------------------------------------
-- 4090 Sales credits
-- ---------------------------------------------------------------------------

CREATE FUNCTION seed_finance_sales_credits(org uuid) RETURNS void LANGUAGE sql AS $$
    INSERT INTO finance_accounts (id, organization_id, code, name, kind)
    VALUES (gen_random_uuid(), org, '4090', 'Sales credits', 'revenue')
    ON CONFLICT (organization_id, code) DO NOTHING;
$$;

CREATE OR REPLACE FUNCTION seed_finance_for_new_organization() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM seed_finance_defaults(NEW.id);
    PERFORM seed_finance_sales_credits(NEW.id);
    RETURN NEW;
END;
$$;

SELECT seed_finance_sales_credits(id) FROM organizations;

-- ---------------------------------------------------------------------------
-- Invoices
-- ---------------------------------------------------------------------------

CREATE TABLE sales_invoices (
    id               uuid                    PRIMARY KEY,
    organization_id  uuid                    NOT NULL REFERENCES organizations (id),
    status           text                    NOT NULL DEFAULT 'draft'
                                             CHECK (status IN ('draft', 'issued', 'cancelled', 'reversed')),
    -- INV-<year>-<number>, given when issued (BD-54).
    year             smallint                CHECK (year BETWEEN 2000 AND 2999),
    number           bigint                  CHECK (number > 0),
    -- One order; one hand-over or stop (per_delivery) or the whole order (per_order_complete).
    order_id         uuid                    NOT NULL,
    stop_id          uuid                    REFERENCES delivery_run_stops (id),
    customer_id      uuid                    NOT NULL,
    site_id          uuid                    NOT NULL,
    -- The customer as invoiced (snapshots on documents).
    customer_code    text                    NOT NULL,
    customer_name    text                    NOT NULL,
    customer_kra_pin text,
    document_style   customer_document_style NOT NULL,
    -- The tax point: the latest delivery on the invoice (rule 4).
    invoice_date     date                    NOT NULL,
    due_date         date                    NOT NULL,
    rounding         text                    NOT NULL CHECK (rounding IN ('per_line', 'per_invoice')),
    net              numeric                 NOT NULL,
    vat              numeric                 NOT NULL,
    gross            numeric                 NOT NULL,
    entry_id         uuid,
    -- eTIMS (rule 7): empty while `etims_enabled` is off.
    etims_invoice_no text,
    etims_cu_serial  text,
    etims_qr         text,
    etims_signed_at  timestamptz,
    created_by       uuid                    NOT NULL REFERENCES users (id),
    created_at       timestamptz             NOT NULL DEFAULT now(),
    issued_by        uuid                    REFERENCES users (id),
    issued_at        timestamptz,
    cancelled_by     uuid                    REFERENCES users (id),
    cancelled_at     timestamptz,
    cancel_reason    text CHECK (cancel_reason IS NULL OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    reversed_at      timestamptz,
    version          integer                 NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    CONSTRAINT sales_invoices_number_once UNIQUE (organization_id, year, number),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, site_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, entry_id) REFERENCES finance_entries (organization_id, id),
    CONSTRAINT sales_invoices_money CHECK (
        scale(net) <= 2 AND scale(vat) <= 2 AND net > 0 AND vat >= 0 AND gross = net + vat
        AND gross < 1e12),
    CONSTRAINT sales_invoices_due CHECK (due_date >= invoice_date),
    CONSTRAINT sales_invoices_issued CHECK (
        (status IN ('issued', 'reversed'))
        = (year IS NOT NULL AND number IS NOT NULL AND entry_id IS NOT NULL
           AND issued_by IS NOT NULL AND issued_at IS NOT NULL)),
    CONSTRAINT sales_invoices_year CHECK (year IS NULL OR year = extract(year FROM invoice_date)),
    CONSTRAINT sales_invoices_cancelled CHECK (
        (status = 'cancelled')
        = (cancelled_by IS NOT NULL AND cancelled_at IS NOT NULL AND cancel_reason IS NOT NULL)),
    CONSTRAINT sales_invoices_reversed CHECK ((status = 'reversed') = (reversed_at IS NOT NULL))
);

CREATE INDEX sales_invoices_status_idx ON sales_invoices (organization_id, status, invoice_date);
CREATE INDEX sales_invoices_customer_idx ON sales_invoices (organization_id, customer_id);
CREATE UNIQUE INDEX sales_invoices_entry_idx ON sales_invoices (entry_id) WHERE entry_id IS NOT NULL;

CREATE TABLE sales_invoice_lines (
    invoice_id      uuid          NOT NULL REFERENCES sales_invoices (id),
    organization_id uuid          NOT NULL,
    line_no         smallint      NOT NULL CHECK (line_no BETWEEN 1 AND 1000),
    delivery_id     uuid          NOT NULL REFERENCES sales_deliveries (id),
    order_id        uuid          NOT NULL,
    order_line_no   integer       NOT NULL,
    sku_id          uuid          NOT NULL,
    product_id      uuid          NOT NULL,
    unit_code       text          NOT NULL,
    -- Sale units: the delivery's quantity (checked below).
    quantity        bigint        NOT NULL CHECK (quantity > 0),
    unit_price      numeric(14,2) NOT NULL CHECK (unit_price > 0),
    tax_code        text          NOT NULL CHECK (tax_code ~ '^[A-Z0-9][A-Z0-9_-]{0,19}$'),
    tax_kind        text          NOT NULL CHECK (tax_kind IN ('vat_standard', 'vat_zero', 'vat_exempt')),
    -- Percent on the invoice date; none for an exempt code.
    tax_rate        numeric       CHECK (tax_rate IS NULL OR (tax_rate >= 0 AND tax_rate <= 100)),
    net             numeric       NOT NULL,
    vat             numeric       NOT NULL,
    gross           numeric       NOT NULL,
    -- Set when the draft is cancelled or the invoice reversed: the delivery is free again.
    released_at     timestamptz,
    PRIMARY KEY (invoice_id, line_no),
    FOREIGN KEY (order_id, order_line_no) REFERENCES sales_order_lines (order_id, line_no),
    CONSTRAINT sales_invoice_lines_rate CHECK ((tax_kind = 'vat_exempt') = (tax_rate IS NULL)),
    CONSTRAINT sales_invoice_lines_money CHECK (
        scale(net) <= 2 AND scale(vat) <= 2 AND net > 0 AND vat >= 0 AND gross = net + vat
        AND net = quantity * unit_price)
);

-- Rule 2: a delivery is on one live line at most.
CREATE UNIQUE INDEX sales_invoice_lines_delivery_once
    ON sales_invoice_lines (delivery_id) WHERE released_at IS NULL;
CREATE INDEX sales_invoice_lines_order_idx ON sales_invoice_lines (organization_id, order_id);

-- A line copies its delivery: same organization, order, line and quantity. So what is
-- invoiced never passes what was delivered.
CREATE FUNCTION check_sales_invoice_line() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (
            SELECT 1 FROM sales_deliveries d JOIN sales_invoices i ON i.id = NEW.invoice_id
            WHERE d.id = NEW.delivery_id AND d.organization_id = NEW.organization_id
              AND i.organization_id = NEW.organization_id AND i.status = 'draft'
              AND d.order_id = NEW.order_id AND i.order_id = NEW.order_id
              AND d.line_no = NEW.order_line_no AND d.quantity = NEW.quantity) THEN
        RAISE EXCEPTION 'an invoice line copies one delivery of the invoice''s order onto a draft'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'sales_invoice_lines_delivery';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER sales_invoice_lines_check BEFORE INSERT ON sales_invoice_lines
    FOR EACH ROW EXECUTE FUNCTION check_sales_invoice_line();

-- Lines never change, except being released once; invoices move draft → issued | cancelled,
-- issued → reversed, and keep their money and customer. Nothing is deleted.
CREATE FUNCTION guard_sales_invoice_line() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' OR OLD.released_at IS NOT NULL OR NEW.released_at IS NULL
       OR (to_jsonb(NEW) - 'released_at') <> (to_jsonb(OLD) - 'released_at') THEN
        RAISE EXCEPTION 'an invoice line is never changed or deleted, only released once'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'sales_invoice_lines_fixed';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER sales_invoice_lines_fixed BEFORE UPDATE OR DELETE ON sales_invoice_lines
    FOR EACH ROW EXECUTE FUNCTION guard_sales_invoice_line();

CREATE FUNCTION guard_sales_invoice() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    kept constant text[] := ARRAY['id', 'organization_id', 'order_id', 'stop_id', 'customer_id',
        'site_id', 'customer_code', 'customer_name', 'customer_kra_pin', 'document_style',
        'invoice_date', 'due_date', 'rounding', 'net', 'vat', 'gross', 'created_by', 'created_at'];
BEGIN
    IF TG_OP = 'DELETE'
       OR NOT ((OLD.status = 'draft' AND NEW.status IN ('issued', 'cancelled'))
               OR (OLD.status = 'issued' AND NEW.status = 'reversed'))
       OR EXISTS (SELECT 1 FROM unnest(kept) k
                  WHERE to_jsonb(NEW) -> k IS DISTINCT FROM to_jsonb(OLD) -> k)
       OR (OLD.status = 'issued' AND (NEW.year, NEW.number, NEW.entry_id)
                                     IS DISTINCT FROM (OLD.year, OLD.number, OLD.entry_id)) THEN
        RAISE EXCEPTION 'an invoice moves draft to issued or cancelled, issued to reversed, and keeps its figures'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'sales_invoices_fixed';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER sales_invoices_fixed BEFORE UPDATE OR DELETE ON sales_invoices
    FOR EACH ROW EXECUTE FUNCTION guard_sales_invoice();

-- Reversing an issued invoice's entry (J2, or `reverse_in`) reverses the invoice and frees
-- its deliveries, in the same transaction.
CREATE FUNCTION reverse_sales_invoice() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE sales_invoice_lines l SET released_at = now()
    FROM sales_invoices i
    WHERE i.id = l.invoice_id AND i.entry_id = NEW.reverses_entry_id
      AND i.organization_id = NEW.organization_id AND i.status = 'issued'
      AND l.released_at IS NULL;
    UPDATE sales_invoices SET status = 'reversed', reversed_at = now(), version = version + 1
    WHERE entry_id = NEW.reverses_entry_id AND organization_id = NEW.organization_id
      AND status = 'issued';
    RETURN NULL;
END;
$$;

CREATE TRIGGER finance_entries_reverse_sales_invoice AFTER INSERT ON finance_entries
    FOR EACH ROW WHEN (NEW.reverses_entry_id IS NOT NULL)
    EXECUTE FUNCTION reverse_sales_invoice();
