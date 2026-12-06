-- Multi-product price change requests (plan `branch-pricing` step 2.2a, decision Q5): a
-- price list import creates one request with a line per product, level and unit, approved
-- in one step. Each line now names its SKU; a request made from one product's page still
-- has `price_changes.sku_id`, an imported one has none.

ALTER TABLE price_change_lines ADD COLUMN sku_id uuid;

-- Existing lines are their request's SKU. The guard allows writes to draft lines only, so
-- it is off while the column is filled.
ALTER TABLE price_change_lines DISABLE TRIGGER price_change_lines_guard;
UPDATE price_change_lines l SET sku_id = c.sku_id
FROM price_changes c
WHERE c.organization_id = l.organization_id AND c.id = l.price_change_id;
ALTER TABLE price_change_lines ENABLE TRIGGER price_change_lines_guard;

ALTER TABLE price_change_lines
    ALTER COLUMN sku_id SET NOT NULL,
    ADD CONSTRAINT price_change_lines_sku_fk
        FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    -- The SKU's weighted-average cost the line was checked against at approval.
    ADD COLUMN average_cost numeric(20,6) CHECK (average_cost IS NULL OR average_cost >= 0),
    DROP CONSTRAINT price_change_lines_line_no_check,
    ADD CONSTRAINT price_change_lines_line_no_check CHECK (line_no BETWEEN 1 AND 5000),
    DROP CONSTRAINT price_change_lines_price_change_id_level_unit_code_key,
    ADD CONSTRAINT price_change_lines_one_price UNIQUE (price_change_id, sku_id, level, unit_code);

CREATE INDEX price_change_lines_sku_idx ON price_change_lines (organization_id, sku_id);

-- One product's request keeps its SKU; an imported one has none.
ALTER TABLE price_changes ALTER COLUMN sku_id DROP NOT NULL;

-- A line of a one-product request is for that product.
CREATE FUNCTION guard_price_change_line_sku() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM price_changes
        WHERE organization_id = NEW.organization_id AND id = NEW.price_change_id
          AND sku_id IS NOT NULL AND sku_id <> NEW.sku_id
    ) THEN
        RAISE EXCEPTION 'a line of a one-product price change is for that product'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER price_change_lines_sku BEFORE INSERT OR UPDATE ON price_change_lines
    FOR EACH ROW EXECUTE FUNCTION guard_price_change_line_sku();

-- The submitted lines stay frozen, the SKU included; approval sets only its evidence
-- (minimum, below minimum, the cost checked against).
CREATE OR REPLACE FUNCTION guard_price_change_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent price_change_status;
BEGIN
    SELECT status INTO parent FROM price_changes
    WHERE id = COALESCE(NEW.price_change_id, OLD.price_change_id);
    IF parent = 'draft' THEN
        RETURN COALESCE(NEW, OLD);
    END IF;
    IF parent = 'submitted' AND TG_OP = 'UPDATE'
       AND (NEW.price_change_id, NEW.organization_id, NEW.line_no, NEW.sku_id, NEW.level,
            NEW.unit_code, NEW.sku_uom_id, NEW.base_quantity, NEW.requested_price, NEW.price)
           IS NOT DISTINCT FROM
           (OLD.price_change_id, OLD.organization_id, OLD.line_no, OLD.sku_id, OLD.level,
            OLD.unit_code, OLD.sku_uom_id, OLD.base_quantity, OLD.requested_price, OLD.price) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'the lines of a price change are frozen once it is submitted'
        USING ERRCODE = 'check_violation';
END $$;
