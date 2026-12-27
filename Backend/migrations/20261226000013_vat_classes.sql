-- Finance F4, plan `finance-revision` 10B: the VAT class of each product.
--
-- A product's class is exempt, zero-rated or standard (16%). It is proposed by finance
-- (`finance.manage`) from the product's HS code and approved by a second person
-- (`finance.approve`), from a date. Approved rows are the history: the class on a day is the
-- latest approved row starting on or before it. Nothing defaults to 16%: with
-- `vat.classes_required` on, a product without an approved class is neither sold nor
-- invoiced (go-live needs it on).
--
-- Landed costs: VAT charged on freight, clearing and the like is recoverable only for goods
-- that are taxed. For exempt goods it is part of the cost.

CREATE TABLE product_vat_classes (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    product_id      uuid        NOT NULL,
    vat_class       text        NOT NULL CHECK (vat_class IN ('exempt', 'zero_rated', 'standard')),
    -- The customs tariff code the class is read from (plan 10B rule 3), digits only.
    hs_code         text        NOT NULL CHECK (hs_code ~ '^[0-9]{4,10}$'),
    kra_item_code   text        CHECK (kra_item_code IS NULL
                                       OR (length(kra_item_code) BETWEEN 1 AND 40
                                           AND kra_item_code = btrim(kra_item_code))),
    reason          text        NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    valid_from      date        NOT NULL,
    status          text        NOT NULL DEFAULT 'proposed'
                                CHECK (status IN ('proposed', 'approved', 'rejected', 'withdrawn')),
    proposed_by     uuid        NOT NULL REFERENCES users (id),
    proposed_at     timestamptz NOT NULL DEFAULT now(),
    decided_by      uuid        REFERENCES users (id),
    decided_at      timestamptz,
    decision_note   text        CHECK (decision_note IS NULL
                                       OR length(btrim(decision_note)) BETWEEN 1 AND 500),
    version         integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    FOREIGN KEY (organization_id, product_id) REFERENCES products (organization_id, id),
    CONSTRAINT product_vat_classes_decided CHECK (
        (status IN ('approved', 'rejected')) = (decided_by IS NOT NULL AND decided_at IS NOT NULL)),
    -- Four eyes: whoever proposed a class never approves or rejects it.
    CONSTRAINT product_vat_classes_two_people CHECK (decided_by IS NULL OR decided_by <> proposed_by),
    CONSTRAINT product_vat_classes_rejection_note CHECK (status <> 'rejected' OR decision_note IS NOT NULL)
);

-- One waiting proposal a product; one approved class a product and day.
CREATE UNIQUE INDEX product_vat_classes_one_proposed
    ON product_vat_classes (organization_id, product_id) WHERE status = 'proposed';
CREATE UNIQUE INDEX product_vat_classes_one_a_day
    ON product_vat_classes (organization_id, product_id, valid_from) WHERE status = 'approved';
CREATE INDEX product_vat_classes_product
    ON product_vat_classes (organization_id, product_id, status, valid_from DESC);

-- What was proposed never changes; a decision is made once.
CREATE FUNCTION guard_product_vat_class() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'VAT classes are kept' USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status <> 'proposed' THEN
        RAISE EXCEPTION 'a decided VAT class never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.product_id, NEW.vat_class, NEW.hs_code, NEW.kra_item_code,
        NEW.reason, NEW.valid_from, NEW.proposed_by, NEW.proposed_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.product_id, OLD.vat_class, OLD.hs_code, OLD.kra_item_code,
        OLD.reason, OLD.valid_from, OLD.proposed_by, OLD.proposed_at) THEN
        RAISE EXCEPTION 'a proposed VAT class is withdrawn and proposed again, not edited'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER product_vat_classes_guard
    BEFORE UPDATE OR DELETE ON product_vat_classes
    FOR EACH ROW EXECUTE FUNCTION guard_product_vat_class();

-- The approved class of a product on a day; NULL when not classified.
CREATE FUNCTION product_vat_class_on(org uuid, product uuid, day date) RETURNS text
LANGUAGE sql STABLE AS $$
    SELECT vat_class FROM product_vat_classes
    WHERE organization_id = org AND product_id = product AND status = 'approved'
      AND valid_from <= day
    ORDER BY valid_from DESC
    LIMIT 1;
$$;

-- With it on, unclassified products are neither sold nor invoiced (plan 10B rule 2).
ALTER TABLE organization_compliance
    ADD COLUMN vat_classes_required boolean NOT NULL DEFAULT false;

-- The VAT charged on a landed cost, beside the cost itself (which stays VAT-exclusive).
ALTER TABLE goods_receipt_charges
    ADD COLUMN vat_amount numeric(14,2)
        CHECK (vat_amount IS NULL OR (vat_amount >= 0 AND scale(vat_amount) <= 2));

-- The part of that VAT a line carries as cost (its goods are exempt or not classified).
ALTER TABLE goods_receipt_line_costs
    ADD COLUMN unrecoverable_vat numeric(14,2) NOT NULL DEFAULT 0
        CHECK (unrecoverable_vat >= 0 AND scale(unrecoverable_vat) <= 2);
ALTER TABLE goods_receipt_line_costs
    DROP CONSTRAINT goods_receipt_line_costs_landed,
    ADD CONSTRAINT goods_receipt_line_costs_landed
        CHECK (landed_value = goods_value + charges + unrecoverable_vat);

-- The VAT percent an order line carries for credit: the product's approved class decides
-- (exempt and zero-rated carry none, standard the first standard code's rate that day); an
-- unclassified product keeps the invoicing settings' code as before.
CREATE OR REPLACE FUNCTION finance_sales_vat_rate(org uuid, product uuid, on_date date)
RETURNS numeric LANGUAGE sql STABLE AS $$
    WITH class AS (
        SELECT product_vat_class_on(org, product, on_date) AS vat_class
    ), invoicing AS (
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
    SELECT CASE (SELECT vat_class FROM class)
        WHEN 'exempt' THEN 0
        WHEN 'zero_rated' THEN 0
        WHEN 'standard' THEN COALESCE((
            SELECT (r ->> 'rate')::numeric
            FROM tax, jsonb_array_elements(tax.value -> 'codes') WITH ORDINALITY c(v, n),
                 jsonb_array_elements(c.v -> 'rates') r
            WHERE c.v ->> 'kind' = 'vat_standard' AND (r ->> 'valid_from')::date <= on_date
            ORDER BY c.n, (r ->> 'valid_from')::date DESC LIMIT 1), 0)
        ELSE COALESCE((
            SELECT (r ->> 'rate')::numeric
            FROM tax, code, jsonb_array_elements(tax.value -> 'codes') c,
                 jsonb_array_elements(c -> 'rates') r
            WHERE c ->> 'code' = code.code AND c ->> 'kind' IN ('vat_standard', 'vat_zero')
              AND (r ->> 'valid_from')::date <= on_date
            ORDER BY (r ->> 'valid_from')::date DESC LIMIT 1), 0)
    END
$$;
