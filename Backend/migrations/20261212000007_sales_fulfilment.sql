-- Sales slice 3 phase 1 (plan `sales-delivery`, ADR 0016): picking into dispatch staging.
--
-- Stock leaves the ledger only at delivery (G1): a pick moves it from the shelf into the
-- site's DISPATCH staging location and consumes the order's reservation; dispatch (phase 2)
-- moves it into transit; delivery issues it from transit. Staging and transit never count as
-- stock to sell or reserve.

-- ---------------------------------------------------------------------------
-- One staging location per site, made on first pick (like transit on first dispatch).
-- ---------------------------------------------------------------------------

CREATE UNIQUE INDEX locations_one_dispatch_per_site
    ON locations (organization_id, branch_id) WHERE location_type = 'dispatch';

-- Whether stock at a location can be sold or reserved: not on its way out (staging, transit).
CREATE FUNCTION location_sellable(loc uuid) RETURNS boolean
LANGUAGE sql STABLE AS $$
    SELECT location_type NOT IN ('transit', 'dispatch') FROM locations WHERE id = loc
$$;

-- ---------------------------------------------------------------------------
-- Ledger rules (ADR 0012 §3) with the fulfilment kinds. Staging and transit stock move only
-- by the postings made for them, and by adjustments.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION check_inventory_posting() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    broken text;
BEGIN
    IF NOT EXISTS (SELECT 1 FROM inventory_entries WHERE posting_id = NEW.id) THEN
        broken := 'a posting has at least one entry';
    ELSIF NEW.kind = 'receipt' AND EXISTS (
            SELECT 1 FROM inventory_entries WHERE posting_id = NEW.id
            AND (quantity < 0 OR bucket NOT IN ('available', 'quarantine'))) THEN
        broken := 'a receipt only adds to available or quarantine';
    ELSIF NEW.kind = 'issue' AND EXISTS (
            SELECT 1 FROM inventory_entries WHERE posting_id = NEW.id
            AND (quantity > 0 OR bucket <> 'available')) THEN
        broken := 'an issue only takes from available';
    ELSIF NEW.kind = 'bucket_move' AND EXISTS (
            SELECT 1 FROM inventory_entries WHERE posting_id = NEW.id
            GROUP BY location_id, sku_id, batch_id HAVING sum(quantity) <> 0) THEN
        broken := 'a bucket move keeps the quantity of each location, SKU and batch';
    ELSIF NEW.kind IN ('receipt', 'issue', 'bucket_move') AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id AND l.location_type = 'transit') THEN
        broken := 'stock in transit moves only by transfers and adjustments';
    ELSIF NEW.kind IN ('receipt', 'issue', 'bucket_move', 'transfer_dispatch', 'transit_release',
                       'transfer_receipt') AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id AND l.location_type = 'dispatch') THEN
        broken := 'staged stock moves only by picking, dispatch, returns and adjustments';
    ELSIF NEW.kind = 'transfer_dispatch' AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id
            AND (e.bucket <> 'available'
                 OR (e.quantity > 0) <> (l.location_type = 'transit'))) THEN
        broken := 'a dispatch moves available stock from the store into transit';
    ELSIF NEW.kind = 'transfer_dispatch' AND EXISTS (
            SELECT 1 FROM inventory_entries WHERE posting_id = NEW.id
            GROUP BY sku_id, batch_id HAVING sum(quantity) <> 0) THEN
        broken := 'a dispatch keeps the quantity of each SKU and batch';
    ELSIF NEW.kind = 'transit_release' AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id
            AND (e.quantity > 0 OR e.bucket <> 'available' OR l.location_type <> 'transit')) THEN
        broken := 'a transit release only takes available stock out of transit';
    ELSIF NEW.kind = 'transfer_receipt' AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id
            AND (e.quantity < 0 OR e.bucket NOT IN ('available', 'damaged')
                 OR l.location_type = 'transit')) THEN
        broken := 'a transfer receipt adds available or damaged stock outside transit';
    ELSIF NEW.kind = 'sales_pick' AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id
            AND (e.bucket <> 'available'
                 OR (e.quantity > 0) <> (l.location_type = 'dispatch')
                 OR l.location_type = 'transit')) THEN
        broken := 'a pick moves available stock from the shelf into dispatch staging';
    ELSIF NEW.kind = 'sales_dispatch' AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id
            AND (e.bucket <> 'available'
                 OR l.location_type <> CASE WHEN e.quantity > 0 THEN 'transit'::location_type
                                            ELSE 'dispatch'::location_type END)) THEN
        broken := 'a sales dispatch moves available stock from staging into transit';
    ELSIF NEW.kind IN ('sales_pick', 'sales_dispatch', 'delivery_return') AND EXISTS (
            SELECT 1 FROM inventory_entries WHERE posting_id = NEW.id
            GROUP BY sku_id, batch_id HAVING sum(quantity) <> 0) THEN
        broken := 'a move within the site keeps the quantity of each SKU and batch';
    ELSIF NEW.kind = 'sales_delivery' AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id
            AND (e.quantity > 0 OR e.bucket <> 'available' OR l.location_type <> 'transit')) THEN
        broken := 'a delivery issues available stock from transit';
    ELSIF NEW.kind = 'delivery_return' AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id
            AND CASE WHEN e.quantity < 0
                     THEN e.bucket <> 'available' OR l.location_type <> 'transit'
                     WHEN l.location_type = 'dispatch' THEN e.bucket <> 'available'
                     ELSE l.location_type = 'transit'
                          OR e.bucket NOT IN ('quarantine', 'damaged') END) THEN
        broken := 'a delivery return moves stock from transit to staging, or to quarantine or damaged';
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id AND kind = 'reversal') THEN
        broken := 'a reversal is not reversed';
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id
            AND kind IN ('transfer_dispatch', 'transit_release', 'transfer_receipt')) THEN
        broken := 'a transfer posting is settled through its transfer, not reversed';
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id
            AND kind IN ('sales_pick', 'sales_dispatch', 'sales_delivery', 'delivery_return')) THEN
        broken := 'a fulfilment posting is settled through its order, not reversed';
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            (SELECT location_id, sku_id, batch_id, bucket, -quantity FROM inventory_entries
             WHERE posting_id = NEW.reverses_posting_id
             EXCEPT
             SELECT location_id, sku_id, batch_id, bucket, quantity FROM inventory_entries
             WHERE posting_id = NEW.id)
            UNION ALL
            (SELECT location_id, sku_id, batch_id, bucket, quantity FROM inventory_entries
             WHERE posting_id = NEW.id
             EXCEPT
             SELECT location_id, sku_id, batch_id, bucket, -quantity FROM inventory_entries
             WHERE posting_id = NEW.reverses_posting_id)) THEN
        broken := 'a reversal negates every entry of the posting it reverses';
    ELSIF EXISTS (
            SELECT 1 FROM inventory_entries e WHERE e.posting_id = NEW.id
            AND (NEW.kind = 'issue' OR (e.bucket = 'available' AND e.quantity > 0))
            AND batch_expired(e.batch_id, NEW.branch_id)) THEN
        broken := 'stock of an expired batch is not issued or made available';
    END IF;
    IF broken IS NOT NULL THEN
        RAISE EXCEPTION '%', broken
            USING ERRCODE = 'check_violation', CONSTRAINT = 'inventory_postings_rules';
    END IF;
    RETURN NULL;
END;
$$;

-- Stock on its way out is never reserved (the reservation guard already refuses transit).
CREATE FUNCTION guard_reservation_staging() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT location_sellable(NEW.location_id) THEN
        RAISE EXCEPTION 'stock is reserved only at an active store location'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_reservations_rules';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER stock_reservations_not_staged BEFORE INSERT ON stock_reservations
    FOR EACH ROW EXECUTE FUNCTION guard_reservation_staging();

-- ---------------------------------------------------------------------------
-- Orders: the picking status and the picked quantity.
-- ---------------------------------------------------------------------------

ALTER TABLE sales_order_lines
    ADD COLUMN picked_quantity bigint NOT NULL DEFAULT 0 CHECK (picked_quantity >= 0),
    DROP CONSTRAINT sales_order_lines_split,
    ADD CONSTRAINT sales_order_lines_split CHECK (
        reserved_quantity + backordered_quantity + cancelled_quantity + picked_quantity <= quantity);

CREATE OR REPLACE FUNCTION guard_sales_order() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'cancelled' THEN
        RAISE EXCEPTION 'a cancelled order never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.number, NEW.customer_id, NEW.created_by, NEW.created_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.number, OLD.customer_id, OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'an order''s number, customer and maker never change'
            USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status <> 'draft' AND NEW.status <> 'draft'
       AND (NEW.site_id, NEW.channel, NEW.source_reference, NEW.fulfilment, NEW.delivery_label,
            NEW.delivery_address, NEW.delivery_town, NEW.delivery_route_id,
            NEW.requested_delivery_on, NEW.note)
           IS DISTINCT FROM
           (OLD.site_id, OLD.channel, OLD.source_reference, OLD.fulfilment, OLD.delivery_label,
            OLD.delivery_address, OLD.delivery_town, OLD.delivery_route_id,
            OLD.requested_delivery_on, OLD.note) THEN
        RAISE EXCEPTION 'an order is edited only as a draft' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.status <> OLD.status AND (OLD.status, NEW.status) NOT IN (
        ('draft', 'awaiting_approval'), ('draft', 'confirmed'), ('draft', 'cancelled'),
        ('awaiting_approval', 'confirmed'), ('awaiting_approval', 'draft'),
        ('awaiting_approval', 'cancelled'), ('confirmed', 'cancelled'),
        ('confirmed', 'picking'), ('picking', 'cancelled')) THEN
        RAISE EXCEPTION 'an order does not go from % to %', OLD.status, NEW.status
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE OR REPLACE FUNCTION guard_sales_order_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent sales_order_status;
BEGIN
    SELECT status INTO parent FROM sales_orders WHERE id = COALESCE(NEW.order_id, OLD.order_id);
    IF parent = 'draft' THEN
        RETURN COALESCE(NEW, OLD);
    END IF;
    IF TG_OP = 'UPDATE' AND parent IN ('awaiting_approval', 'confirmed', 'picking')
       AND (NEW.order_id, NEW.organization_id, NEW.line_no, NEW.sku_id, NEW.unit_code,
            NEW.sku_uom_id, NEW.per_unit, NEW.quantity, NEW.if_short, NEW.override_price,
            NEW.override_reason)
           IS NOT DISTINCT FROM
           (OLD.order_id, OLD.organization_id, OLD.line_no, OLD.sku_id, OLD.unit_code,
            OLD.sku_uom_id, OLD.per_unit, OLD.quantity, OLD.if_short, OLD.override_price,
            OLD.override_reason)
       AND NEW.picked_quantity >= OLD.picked_quantity THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'the lines of an order are frozen once it is confirmed'
        USING ERRCODE = 'check_violation';
END $$;

-- Rule 9 with picking: an order being picked still counts against credit (G11 keeps it open
-- until delivery is followed by a balance upload; phase 2).
CREATE OR REPLACE FUNCTION customer_open_orders(org uuid, customer uuid) RETURNS numeric
LANGUAGE sql STABLE AS $$
    SELECT COALESCE(sum((l.quantity - l.cancelled_quantity) * l.unit_price), 0)::numeric(16,2)
    FROM sales_orders o
    JOIN sales_order_lines l ON l.order_id = o.id
    WHERE o.organization_id = org AND o.customer_id = customer
      AND o.status IN ('awaiting_approval', 'confirmed', 'picking')
$$;

-- ---------------------------------------------------------------------------
-- Pick lists (PL-00001 per organization): one site, one or more orders, one line per order
-- line to pick. A line is picked once: in full, in part (the rest short) or not at all.
-- ---------------------------------------------------------------------------

CREATE TYPE pick_list_status AS ENUM ('open', 'completed');
CREATE TYPE pick_line_status AS ENUM ('pending', 'picked', 'short');
CREATE TYPE pick_short_reason AS ENUM ('not_found', 'damaged', 'expired', 'count_short', 'other');

CREATE TABLE pick_list_numbers (
    organization_id uuid    PRIMARY KEY REFERENCES organizations (id),
    last_number     integer NOT NULL CHECK (last_number > 0)
);

CREATE TABLE pick_lists (
    id              uuid             PRIMARY KEY,
    organization_id uuid             NOT NULL REFERENCES organizations (id),
    number          integer          NOT NULL CHECK (number > 0),
    site_id         uuid             NOT NULL,
    status          pick_list_status NOT NULL DEFAULT 'open',
    created_by      uuid             NOT NULL REFERENCES users (id),
    created_at      timestamptz      NOT NULL DEFAULT now(),
    completed_at    timestamptz,
    version         integer          NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, site_id) REFERENCES branches (organization_id, id),
    CONSTRAINT pick_lists_completed CHECK ((status = 'completed') = (completed_at IS NOT NULL))
);

CREATE INDEX pick_lists_site_idx ON pick_lists (organization_id, site_id, status, number DESC);

CREATE TABLE pick_list_lines (
    id                 uuid              PRIMARY KEY,
    pick_list_id       uuid              NOT NULL REFERENCES pick_lists (id),
    line_no            integer           NOT NULL CHECK (line_no BETWEEN 1 AND 2000),
    organization_id    uuid              NOT NULL,
    order_id           uuid              NOT NULL,
    order_line_no      integer           NOT NULL,
    sku_id             uuid              NOT NULL,
    per_unit           bigint            NOT NULL CHECK (per_unit > 0),
    -- Units to pick: the line's reserved quantity when the list was made.
    quantity           bigint            NOT NULL CHECK (quantity > 0),
    status             pick_line_status  NOT NULL DEFAULT 'pending',
    picked_quantity    bigint            NOT NULL DEFAULT 0 CHECK (picked_quantity >= 0),
    short_quantity     bigint            NOT NULL DEFAULT 0 CHECK (short_quantity >= 0),
    short_reason       pick_short_reason,
    short_note         text              CHECK (short_note IS NULL
                                                OR length(btrim(short_note)) BETWEEN 1 AND 500),
    swap_reason        text              CHECK (swap_reason IS NULL
                                                OR length(btrim(swap_reason)) BETWEEN 1 AND 500),
    posting_id         uuid              REFERENCES inventory_postings (id),
    picked_by          uuid              REFERENCES users (id),
    picked_at          timestamptz,
    UNIQUE (pick_list_id, line_no),
    FOREIGN KEY (organization_id, pick_list_id) REFERENCES pick_lists (organization_id, id),
    FOREIGN KEY (order_id, order_line_no) REFERENCES sales_order_lines (order_id, line_no),
    CONSTRAINT pick_list_lines_split CHECK (
        status = 'pending' AND picked_quantity = 0 AND short_quantity = 0
        OR status <> 'pending' AND picked_quantity + short_quantity = quantity),
    CONSTRAINT pick_list_lines_short CHECK (
        (status = 'short') = (short_quantity > 0)
        AND (short_quantity > 0) = (short_reason IS NOT NULL)
        AND (short_reason IS DISTINCT FROM 'other' OR short_note IS NOT NULL)),
    CONSTRAINT pick_list_lines_done CHECK (
        (status = 'pending') = (picked_by IS NULL AND picked_at IS NULL)
        AND (picked_quantity > 0) = (posting_id IS NOT NULL))
);

-- An order line is on at most one list still to be picked.
CREATE UNIQUE INDEX pick_list_lines_one_open
    ON pick_list_lines (order_id, order_line_no) WHERE status = 'pending';
CREATE INDEX pick_list_lines_order_idx ON pick_list_lines (organization_id, order_id);

-- An open list changes only its version (each pick) and, once, to completed; a line only from
-- pending to done, once.
CREATE FUNCTION guard_pick_list() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'completed' OR NEW.version <> OLD.version + 1
       OR (NEW.status = 'completed') <> (NEW.completed_at IS NOT NULL)
       OR (NEW.id, NEW.organization_id, NEW.number, NEW.site_id, NEW.created_by, NEW.created_at)
          IS DISTINCT FROM
          (OLD.id, OLD.organization_id, OLD.number, OLD.site_id, OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'a pick list changes only as its lines are picked' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER pick_lists_guard BEFORE UPDATE ON pick_lists
    FOR EACH ROW EXECUTE FUNCTION guard_pick_list();
CREATE TRIGGER pick_lists_no_delete BEFORE DELETE ON pick_lists
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER pick_lists_no_truncate BEFORE TRUNCATE ON pick_lists
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

CREATE FUNCTION guard_pick_list_line() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status <> 'pending'
       OR (NEW.id, NEW.pick_list_id, NEW.line_no, NEW.organization_id, NEW.order_id,
           NEW.order_line_no, NEW.sku_id, NEW.per_unit, NEW.quantity)
          IS DISTINCT FROM
          (OLD.id, OLD.pick_list_id, OLD.line_no, OLD.organization_id, OLD.order_id,
           OLD.order_line_no, OLD.sku_id, OLD.per_unit, OLD.quantity) THEN
        RAISE EXCEPTION 'a pick line is picked once' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER pick_list_lines_guard BEFORE UPDATE ON pick_list_lines
    FOR EACH ROW EXECUTE FUNCTION guard_pick_list_line();
CREATE TRIGGER pick_list_lines_no_delete BEFORE DELETE ON pick_list_lines
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER pick_list_lines_no_truncate BEFORE TRUNCATE ON pick_list_lines
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
