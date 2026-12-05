-- Pricing phase 2 (BD-07): what each goods receipt line cost, landed.
--
-- A receipt line's price is the supplier's price per order unit, VAT-exclusive and net of
-- discounts: the invoice price entered on the receipt, or else the purchase order line's
-- agreed price. Extra landed costs (freight, duty, IDF, RDL, clearing) are entered on the
-- draft receipt by whoever may post it, and spread over the lines by value when it posts.
-- Posting records each line's landed cost once; it never changes afterwards.

-- The invoice price per order unit, when it differs from the order or the order has none.
ALTER TABLE goods_receipt_lines
    ADD COLUMN unit_price numeric(14,2)
        CHECK (unit_price IS NULL OR (unit_price > 0 AND scale(unit_price) <= 2));

CREATE TYPE landed_cost_kind AS ENUM ('freight', 'duty', 'idf', 'rdl', 'clearing', 'other');

-- Extra landed costs of one receipt, KES excluding recoverable VAT. Storage is never one
-- (IAS 2). Changed only while the receipt is a draft, replaced as a set.
CREATE TABLE goods_receipt_charges (
    goods_receipt_id uuid             NOT NULL,
    charge_no        smallint         NOT NULL CHECK (charge_no BETWEEN 1 AND 20),
    organization_id  uuid             NOT NULL,
    kind             landed_cost_kind NOT NULL,
    amount           numeric(14,2)    NOT NULL CHECK (amount > 0 AND scale(amount) <= 2),
    description      text             CHECK (description IS NULL OR length(btrim(description)) BETWEEN 1 AND 200),
    PRIMARY KEY (goods_receipt_id, charge_no),
    FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id)
);

CREATE FUNCTION guard_goods_receipt_charge() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (SELECT status FROM goods_receipts
        WHERE id = COALESCE(NEW.goods_receipt_id, OLD.goods_receipt_id)) <> 'draft' THEN
        RAISE EXCEPTION 'the landed costs of a posted goods receipt never change'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN COALESCE(NEW, OLD);
END $$;

CREATE TRIGGER goods_receipt_charges_fixed
    BEFORE INSERT OR UPDATE OR DELETE ON goods_receipt_charges
    FOR EACH ROW EXECUTE FUNCTION guard_goods_receipt_charge();

-- Each line's landed cost, written in the transaction that posts the receipt (while it is
-- still a draft, just before it is marked posted) and never changed.
CREATE TABLE goods_receipt_line_costs (
    goods_receipt_id uuid          NOT NULL,
    line_no          smallint      NOT NULL,
    organization_id  uuid          NOT NULL,
    sku_id           uuid          NOT NULL,
    -- Ordered plus bonus, in the SKU's base unit: the ledger entry's quantity.
    base_quantity    bigint        NOT NULL CHECK (base_quantity > 0),
    -- Per order unit; absent only on a line of free goods alone.
    unit_price       numeric(14,2) CHECK (unit_price IS NULL OR unit_price > 0),
    price_source     text          NOT NULL CHECK (price_source IN ('receipt', 'order', 'none')),
    -- Ordered quantity × unit price; bonus is free.
    goods_value      numeric(18,2) NOT NULL CHECK (goods_value >= 0),
    -- This line's share of the receipt's extra landed costs.
    charges          numeric(18,2) NOT NULL CHECK (charges >= 0),
    landed_value     numeric(18,2) NOT NULL,
    -- landed_value / base_quantity, 6 decimal places, half away from zero.
    unit_cost        numeric(20,6) NOT NULL CHECK (unit_cost >= 0),
    PRIMARY KEY (goods_receipt_id, line_no),
    FOREIGN KEY (goods_receipt_id, line_no) REFERENCES goods_receipt_lines (goods_receipt_id, line_no),
    FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    CONSTRAINT goods_receipt_line_costs_landed CHECK (landed_value = goods_value + charges),
    CONSTRAINT goods_receipt_line_costs_priced
        CHECK ((price_source = 'none') = (unit_price IS NULL) AND (unit_price IS NOT NULL OR goods_value = 0))
);

CREATE FUNCTION guard_goods_receipt_line_cost() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (SELECT status FROM goods_receipts WHERE id = NEW.goods_receipt_id) <> 'draft' THEN
        RAISE EXCEPTION 'a goods receipt is costed once, when it posts'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER goods_receipt_line_costs_once
    BEFORE INSERT ON goods_receipt_line_costs
    FOR EACH ROW EXECUTE FUNCTION guard_goods_receipt_line_cost();

CREATE TRIGGER goods_receipt_line_costs_append_only
    BEFORE UPDATE OR DELETE ON goods_receipt_line_costs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TRIGGER goods_receipt_line_costs_no_truncate
    BEFORE TRUNCATE ON goods_receipt_line_costs
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
