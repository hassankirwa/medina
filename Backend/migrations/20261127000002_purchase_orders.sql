-- Increment 7 core, step 7.2 (ADR 0013): purchase orders.
--
-- An order is drafted for one supplier and one receiving site, submitted, approved by a
-- second person, issued (sent to the supplier by hand), then received in parts (step 7.3).
-- It ends `received`, `cancelled` (nothing received) or `closed` (the rest will not come).
-- The application checks permissions and the people involved; these rules are the last line.

CREATE TYPE purchase_order_status AS ENUM (
    'draft', 'submitted', 'approved', 'issued', 'partially_received', 'received',
    'cancelled', 'closed'
);

-- Next order number per organization, so numbers have no gaps (a rolled-back order gives
-- its number back with its transaction).
CREATE TABLE purchase_order_numbers (
    organization_id uuid   PRIMARY KEY REFERENCES organizations (id),
    last_number     bigint NOT NULL CHECK (last_number > 0)
);

CREATE TABLE purchase_orders (
    id              uuid                  PRIMARY KEY,
    organization_id uuid                  NOT NULL REFERENCES organizations (id),
    number          bigint                NOT NULL CHECK (number > 0),
    supplier_id     uuid                  NOT NULL,
    -- The receiving site: a branch or the main warehouse.
    branch_id       uuid                  NOT NULL,
    status          purchase_order_status NOT NULL DEFAULT 'draft',
    expected_on     date,
    notes           text                  CHECK (notes IS NULL OR length(btrim(notes)) BETWEEN 1 AND 1000),
    created_by      uuid                  NOT NULL REFERENCES users (id),
    created_at      timestamptz           NOT NULL DEFAULT now(),
    updated_by      uuid                  NOT NULL REFERENCES users (id),
    updated_at      timestamptz           NOT NULL DEFAULT now(),
    submitted_by    uuid                  REFERENCES users (id),
    submitted_at    timestamptz,
    approved_by     uuid                  REFERENCES users (id),
    approved_at     timestamptz,
    -- The approver's comment when sending the order back to draft.
    return_comment  text                  CHECK (return_comment IS NULL
                                                 OR length(btrim(return_comment)) BETWEEN 1 AND 1000),
    -- How and when it was sent to the supplier; nothing is sent automatically.
    issue_method    text                  CHECK (issue_method IN ('email', 'phone', 'in_person', 'portal', 'other')),
    issue_reference text                  CHECK (issue_reference IS NULL
                                                 OR length(btrim(issue_reference)) BETWEEN 1 AND 200),
    issued_by       uuid                  REFERENCES users (id),
    issued_at       timestamptz,
    -- Who cancelled or closed it, and why.
    ended_by        uuid                  REFERENCES users (id),
    ended_at        timestamptz,
    end_reason      text                  CHECK (end_reason IS NULL OR length(btrim(end_reason)) BETWEEN 1 AND 500),
    version         integer               NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, supplier_id) REFERENCES suppliers (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT purchase_orders_submitted CHECK (
        (status IN ('draft', 'cancelled'))
        OR (submitted_by IS NOT NULL AND submitted_at IS NOT NULL)),
    CONSTRAINT purchase_orders_draft_unsubmitted CHECK (
        status <> 'draft' OR (submitted_by IS NULL AND approved_by IS NULL AND issued_at IS NULL)),
    -- Four eyes: the approver neither drafted nor submitted the order (the application
    -- also excludes everyone who edited it).
    CONSTRAINT purchase_orders_second_person CHECK (
        approved_by IS NULL
        OR (approved_by <> created_by AND approved_by <> submitted_by AND approved_at IS NOT NULL)),
    CONSTRAINT purchase_orders_approved CHECK (
        status NOT IN ('approved', 'issued', 'partially_received', 'received', 'closed')
        OR approved_by IS NOT NULL),
    CONSTRAINT purchase_orders_issued CHECK (
        status NOT IN ('issued', 'partially_received', 'received', 'closed')
        OR (issued_by IS NOT NULL AND issued_at IS NOT NULL AND issue_method IS NOT NULL)),
    CONSTRAINT purchase_orders_ended CHECK (
        (status IN ('cancelled', 'closed'))
        = (ended_by IS NOT NULL AND ended_at IS NOT NULL AND end_reason IS NOT NULL))
);

CREATE INDEX purchase_orders_list_idx ON purchase_orders (organization_id, number DESC);
CREATE INDEX purchase_orders_supplier_idx ON purchase_orders (organization_id, supplier_id);

-- An order changes only along its lifecycle; who it is from and for never changes.
CREATE FUNCTION guard_purchase_order() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.organization_id IS DISTINCT FROM OLD.organization_id
       OR NEW.number IS DISTINCT FROM OLD.number
       OR NEW.supplier_id IS DISTINCT FROM OLD.supplier_id
       OR NEW.branch_id IS DISTINCT FROM OLD.branch_id
       OR NEW.created_by IS DISTINCT FROM OLD.created_by
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'a purchase order''s number, supplier, site and drafter never change'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.status <> OLD.status AND NOT (OLD.status, NEW.status) IN (
        ('draft', 'submitted'), ('draft', 'cancelled'),
        ('submitted', 'approved'), ('submitted', 'draft'), ('submitted', 'cancelled'),
        ('approved', 'issued'), ('approved', 'cancelled'),
        ('issued', 'partially_received'), ('issued', 'received'), ('issued', 'cancelled'),
        ('partially_received', 'received'), ('partially_received', 'closed')
    ) THEN
        RAISE EXCEPTION 'a purchase order cannot go from % to %', OLD.status, NEW.status
            USING ERRCODE = 'check_violation';
    END IF;
    -- Only a draft is edited; later steps change only their own columns.
    IF OLD.status <> 'draft' AND NEW.status = OLD.status
       AND (NEW.expected_on IS DISTINCT FROM OLD.expected_on
            OR NEW.notes IS DISTINCT FROM OLD.notes) THEN
        RAISE EXCEPTION 'only a draft purchase order can be edited'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER purchase_orders_lifecycle BEFORE UPDATE ON purchase_orders
    FOR EACH ROW EXECUTE FUNCTION guard_purchase_order();

CREATE TRIGGER purchase_orders_no_delete BEFORE DELETE ON purchase_orders
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- What is ordered: one SKU in one purchase unit, with the unit version and its factor as
-- they were when the line was written (ADR 0010), so later unit changes do not alter it.
CREATE TABLE purchase_order_lines (
    purchase_order_id  uuid          NOT NULL,
    line_no            smallint      NOT NULL CHECK (line_no BETWEEN 1 AND 200),
    organization_id    uuid          NOT NULL,
    sku_id             uuid          NOT NULL,
    supplier_item_id   uuid          NOT NULL,
    sku_uom_id         uuid          NOT NULL,
    unit_code          text          NOT NULL CHECK (unit_code ~ '^[a-z][a-z_]{0,29}$'),
    conversion_version integer       NOT NULL CHECK (conversion_version > 0),
    -- One unit is factor_numerator / factor_denominator base units.
    factor_numerator   integer       NOT NULL CHECK (factor_numerator > 0),
    factor_denominator integer       NOT NULL CHECK (factor_denominator > 0),
    -- In the line's unit.
    quantity           bigint        NOT NULL CHECK (quantity > 0),
    base_quantity      bigint        NOT NULL CHECK (base_quantity > 0),
    -- Agreed price per unit in KES: a reference for the invoice, not a valuation (BD-07).
    unit_price         numeric(14,2) CHECK (unit_price IS NULL OR unit_price > 0),
    -- Written by goods receipts (step 7.3), in the line's unit; never more than ordered.
    received_quantity  bigint        NOT NULL DEFAULT 0 CHECK (received_quantity BETWEEN 0 AND quantity),
    -- The supplier's free goods: kept apart, never counted against the order (BD-37).
    bonus_quantity     bigint        NOT NULL DEFAULT 0 CHECK (bonus_quantity >= 0),
    PRIMARY KEY (purchase_order_id, line_no),
    CONSTRAINT purchase_order_lines_one_per_unit UNIQUE (purchase_order_id, sku_id, unit_code),
    FOREIGN KEY (organization_id, purchase_order_id) REFERENCES purchase_orders (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, sku_id, sku_uom_id) REFERENCES sku_uoms (organization_id, sku_id, id),
    FOREIGN KEY (organization_id, supplier_item_id) REFERENCES supplier_items (organization_id, id),
    CONSTRAINT purchase_order_lines_exact_conversion
        CHECK (base_quantity::numeric * factor_denominator = quantity::numeric * factor_numerator)
);

-- Lines are written only while the order is a draft. Afterwards only receipts add to the
-- received and bonus quantities, which never go down.
CREATE FUNCTION guard_purchase_order_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    order_status purchase_order_status;
BEGIN
    SELECT status INTO order_status FROM purchase_orders
    WHERE id = COALESCE(NEW.purchase_order_id, OLD.purchase_order_id);
    IF TG_OP = 'UPDATE'
       AND (NEW.received_quantity, NEW.bonus_quantity) IS DISTINCT FROM (OLD.received_quantity, OLD.bonus_quantity) THEN
        IF NEW.received_quantity < OLD.received_quantity OR NEW.bonus_quantity < OLD.bonus_quantity THEN
            RAISE EXCEPTION 'received quantities are never reduced' USING ERRCODE = 'check_violation';
        END IF;
        IF order_status NOT IN ('issued', 'partially_received') THEN
            RAISE EXCEPTION 'only an issued purchase order is received (it is %)', order_status
                USING ERRCODE = 'check_violation';
        END IF;
        IF (NEW.purchase_order_id, NEW.line_no, NEW.organization_id, NEW.sku_id, NEW.supplier_item_id,
            NEW.sku_uom_id, NEW.unit_code, NEW.conversion_version, NEW.factor_numerator,
            NEW.factor_denominator, NEW.quantity, NEW.base_quantity, NEW.unit_price)
           IS DISTINCT FROM
           (OLD.purchase_order_id, OLD.line_no, OLD.organization_id, OLD.sku_id, OLD.supplier_item_id,
            OLD.sku_uom_id, OLD.unit_code, OLD.conversion_version, OLD.factor_numerator,
            OLD.factor_denominator, OLD.quantity, OLD.base_quantity, OLD.unit_price) THEN
            RAISE EXCEPTION 'a receipt changes only received quantities' USING ERRCODE = 'check_violation';
        END IF;
    ELSIF order_status <> 'draft' THEN
        RAISE EXCEPTION 'the lines of a % purchase order are fixed', order_status
            USING ERRCODE = 'check_violation';
    ELSIF TG_OP = 'INSERT' AND (NEW.received_quantity, NEW.bonus_quantity) <> (0, 0) THEN
        RAISE EXCEPTION 'a new line has received nothing' USING ERRCODE = 'check_violation';
    END IF;
    RETURN COALESCE(NEW, OLD);
END $$;

CREATE TRIGGER purchase_order_lines_fixed BEFORE INSERT OR UPDATE OR DELETE ON purchase_order_lines
    FOR EACH ROW EXECUTE FUNCTION guard_purchase_order_line();

CREATE INDEX purchase_order_lines_sku_idx ON purchase_order_lines (organization_id, sku_id);
