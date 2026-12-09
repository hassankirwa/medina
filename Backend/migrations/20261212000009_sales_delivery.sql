-- Sales slice 3 phase 2 (plan `sales-delivery`, ADR 0016): packing, delivery runs, dispatch,
-- proof of delivery, counter hand-over, and putting picked stock back when it is cancelled.
--
-- Stock leaves the ledger at delivery (G1). Each order line now says where its picked units
-- are: staged (picked, not yet checked), packed (checked, ready), in transit (on a dispatched
-- run) or delivered; `sales_order_stock` holds the same per batch and the location each batch
-- was picked from, so every later posting knows what to move.

-- ---------------------------------------------------------------------------
-- Ledger rules with pick returns (staging back to the shelf) and expired returns from the road.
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
    ELSIF NEW.kind IN ('sales_pick', 'sales_dispatch', 'delivery_return', 'pick_return') AND EXISTS (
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
                          OR e.bucket NOT IN ('quarantine', 'damaged', 'expired') END) THEN
        broken := 'a delivery return moves stock from transit to staging, or to quarantine, damaged or expired';
    ELSIF NEW.kind = 'pick_return' AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id
            AND CASE WHEN e.quantity < 0
                     THEN e.bucket <> 'available' OR l.location_type <> 'dispatch'
                     ELSE l.location_type IN ('transit', 'dispatch')
                          OR e.bucket NOT IN ('available', 'expired') END) THEN
        broken := 'a pick return moves staged stock back to a store location';
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id AND kind = 'reversal') THEN
        broken := 'a reversal is not reversed';
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id
            AND kind IN ('transfer_dispatch', 'transit_release', 'transfer_receipt')) THEN
        broken := 'a transfer posting is settled through its transfer, not reversed';
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id
            AND kind IN ('sales_pick', 'sales_dispatch', 'sales_delivery', 'delivery_return',
                         'pick_return')) THEN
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

-- ---------------------------------------------------------------------------
-- Where an order line's picked units are (sale units) and, per batch, in base units.
-- ---------------------------------------------------------------------------

ALTER TABLE sales_order_lines
    ADD COLUMN staged_quantity     bigint NOT NULL DEFAULT 0 CHECK (staged_quantity >= 0),
    ADD COLUMN packed_quantity     bigint NOT NULL DEFAULT 0 CHECK (packed_quantity >= 0),
    ADD COLUMN in_transit_quantity bigint NOT NULL DEFAULT 0 CHECK (in_transit_quantity >= 0),
    ADD COLUMN delivered_quantity  bigint NOT NULL DEFAULT 0 CHECK (delivered_quantity >= 0);

UPDATE sales_order_lines SET staged_quantity = picked_quantity WHERE picked_quantity > 0;

ALTER TABLE sales_order_lines
    ADD CONSTRAINT sales_order_lines_stages CHECK (
        staged_quantity + packed_quantity + in_transit_quantity + delivered_quantity
        = picked_quantity);

CREATE TABLE sales_order_stock (
    organization_id uuid   NOT NULL,
    order_id        uuid   NOT NULL,
    line_no         integer NOT NULL,
    batch_id        uuid   NOT NULL REFERENCES batches (id),
    -- The store location the batch was picked from: where a pick return or a quarantined
    -- return goes.
    location_id     uuid   NOT NULL REFERENCES locations (id),
    staged          bigint NOT NULL DEFAULT 0 CHECK (staged >= 0),
    packed          bigint NOT NULL DEFAULT 0 CHECK (packed >= 0),
    in_transit      bigint NOT NULL DEFAULT 0 CHECK (in_transit >= 0),
    delivered       bigint NOT NULL DEFAULT 0 CHECK (delivered >= 0),
    PRIMARY KEY (order_id, line_no, batch_id, location_id),
    FOREIGN KEY (order_id, line_no) REFERENCES sales_order_lines (order_id, line_no)
);

-- Picks recorded before this migration: their batches from the pick postings.
INSERT INTO sales_order_stock (organization_id, order_id, line_no, batch_id, location_id, staged)
SELECT pl.organization_id, pl.order_id, pl.order_line_no, e.batch_id, e.location_id,
       sum(-e.quantity)
FROM pick_list_lines pl
JOIN inventory_entries e ON e.posting_id = pl.posting_id AND e.quantity < 0
WHERE pl.posting_id IS NOT NULL
GROUP BY pl.organization_id, pl.order_id, pl.order_line_no, e.batch_id, e.location_id;

-- ---------------------------------------------------------------------------
-- Orders after picking. The status follows the lines (`sales_order_progress`): on the road,
-- ready (packed), being picked or packed, partly delivered with more to come, confirmed,
-- delivered, partly delivered (some never delivered), or cancelled.
-- ---------------------------------------------------------------------------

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
        ('awaiting_approval', 'cancelled'))
       AND NOT (OLD.status IN ('confirmed', 'picking', 'packed', 'dispatched', 'partly_delivered')
                AND NEW.status IN ('confirmed', 'picking', 'packed', 'dispatched',
                                   'partly_delivered', 'delivered', 'cancelled')) THEN
        RAISE EXCEPTION 'an order does not go from % to %', OLD.status, NEW.status
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

-- After confirmation a line's product, unit, quantity, price and short choice never change;
-- its quantities move with approval, picking, packing, dispatch, delivery and cancelling.
CREATE OR REPLACE FUNCTION guard_sales_order_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent sales_order_status;
BEGIN
    SELECT status INTO parent FROM sales_orders WHERE id = COALESCE(NEW.order_id, OLD.order_id);
    IF parent = 'draft' THEN
        RETURN COALESCE(NEW, OLD);
    END IF;
    IF TG_OP = 'UPDATE' AND parent <> 'cancelled'
       AND (NEW.order_id, NEW.organization_id, NEW.line_no, NEW.sku_id, NEW.unit_code,
            NEW.sku_uom_id, NEW.per_unit, NEW.quantity, NEW.if_short, NEW.override_price,
            NEW.override_reason)
           IS NOT DISTINCT FROM
           (OLD.order_id, OLD.organization_id, OLD.line_no, OLD.sku_id, OLD.unit_code,
            OLD.sku_uom_id, OLD.per_unit, OLD.quantity, OLD.if_short, OLD.override_price,
            OLD.override_reason) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'the lines of an order are frozen once it is confirmed'
        USING ERRCODE = 'check_violation';
END $$;

CREATE FUNCTION sales_order_progress(o uuid) RETURNS sales_order_status
LANGUAGE sql STABLE AS $$
    SELECT CASE
        WHEN bool_or(l.in_transit_quantity > 0) THEN 'dispatched'
        WHEN bool_or(l.packed_quantity > 0) THEN 'packed'
        WHEN bool_or(l.staged_quantity > 0)
             OR EXISTS (SELECT 1 FROM pick_list_lines pl
                        WHERE pl.order_id = o AND pl.status = 'pending') THEN 'picking'
        WHEN bool_or(l.reserved_quantity + l.backordered_quantity > 0)
             THEN CASE WHEN sum(l.delivered_quantity) > 0 THEN 'partly_delivered'
                       ELSE 'confirmed' END
        -- Nothing left to send: delivered if anything was (the rest cancelled), else cancelled.
        WHEN sum(l.delivered_quantity) > 0 THEN 'delivered'
        ELSE 'cancelled'
    END::sales_order_status
    FROM sales_order_lines l WHERE l.order_id = o
$$;

-- ---------------------------------------------------------------------------
-- Packing check (G4): the units picked since the last check, counted by someone who did not
-- pick them, unless a head of branch overrides with a reason (a one-person branch).
-- ---------------------------------------------------------------------------

CREATE TYPE sales_order_pack_outcome AS ENUM ('packed', 'sent_back');

CREATE TABLE sales_order_packs (
    id              uuid                     PRIMARY KEY,
    organization_id uuid                     NOT NULL,
    order_id        uuid                     NOT NULL,
    outcome         sales_order_pack_outcome NOT NULL,
    -- [{line_no, quantity}] as counted, in sale units.
    counts          jsonb                    NOT NULL DEFAULT '[]'::jsonb,
    cartons         integer                  CHECK (cartons IS NULL OR cartons BETWEEN 1 AND 1000),
    note            text                     CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 500),
    override_reason text                     CHECK (override_reason IS NULL
                                                    OR length(btrim(override_reason)) BETWEEN 1 AND 500),
    packed_by       uuid                     NOT NULL REFERENCES users (id),
    packed_at       timestamptz              NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    CONSTRAINT sales_order_packs_outcome CHECK (
        (outcome = 'packed') = (cartons IS NOT NULL)
        AND (outcome <> 'sent_back' OR note IS NOT NULL)
        AND (outcome = 'packed' OR override_reason IS NULL))
);

CREATE INDEX sales_order_packs_order_idx ON sales_order_packs (order_id, packed_at);

CREATE FUNCTION guard_sales_order_pack() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.outcome = 'packed' AND NEW.override_reason IS NULL AND EXISTS (
        SELECT 1 FROM pick_list_lines pl
        WHERE pl.order_id = NEW.order_id AND pl.picked_by = NEW.packed_by
          AND pl.picked_quantity > 0
          AND pl.picked_at > COALESCE(
              (SELECT max(p.packed_at) FROM sales_order_packs p
               WHERE p.order_id = NEW.order_id AND p.outcome = 'packed'), '-infinity')) THEN
        RAISE EXCEPTION 'packing is checked by someone other than the picker'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'sales_order_packs_four_eyes';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER sales_order_packs_four_eyes BEFORE INSERT ON sales_order_packs
    FOR EACH ROW EXECUTE FUNCTION guard_sales_order_pack();
CREATE TRIGGER sales_order_packs_no_update BEFORE UPDATE OR DELETE ON sales_order_packs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER sales_order_packs_no_truncate BEFORE TRUNCATE ON sales_order_packs
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- ---------------------------------------------------------------------------
-- Delivery runs (DR-00001 per organization): one site's vehicle on one day, its stops in
-- order. A stop is a packed order or an already-dispatched transfer (G5, G6). Dispatching the
-- run moves every order's packed stock into transit in one transaction; the warehouse records
-- each stop's outcome when the driver is back (G7, BD-49).
-- ---------------------------------------------------------------------------

CREATE TYPE delivery_run_status AS ENUM ('planned', 'dispatched', 'completed');
CREATE TYPE delivery_stop_kind AS ENUM ('order', 'transfer');
CREATE TYPE delivery_stop_status AS ENUM ('pending', 'delivered', 'partly_delivered', 'failed');
CREATE TYPE delivery_failure_reason AS ENUM ('closed', 'refused', 'wrong_address', 'other');

CREATE TABLE delivery_run_numbers (
    organization_id uuid    PRIMARY KEY REFERENCES organizations (id),
    last_number     integer NOT NULL CHECK (last_number > 0)
);

CREATE TABLE delivery_runs (
    id              uuid                PRIMARY KEY,
    organization_id uuid                NOT NULL REFERENCES organizations (id),
    number          integer             NOT NULL CHECK (number > 0),
    site_id         uuid                NOT NULL,
    route_id        uuid,
    run_date        date                NOT NULL,
    vehicle         text                CHECK (vehicle IS NULL OR length(btrim(vehicle)) BETWEEN 1 AND 100),
    driver          text                CHECK (driver IS NULL OR length(btrim(driver)) BETWEEN 1 AND 100),
    note            text                CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 500),
    status          delivery_run_status NOT NULL DEFAULT 'planned',
    created_by      uuid                NOT NULL REFERENCES users (id),
    created_at      timestamptz         NOT NULL DEFAULT now(),
    updated_by      uuid                NOT NULL REFERENCES users (id),
    updated_at      timestamptz         NOT NULL DEFAULT now(),
    dispatched_by   uuid                REFERENCES users (id),
    dispatched_at   timestamptz,
    completed_at    timestamptz,
    version         integer             NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, site_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, route_id) REFERENCES delivery_routes (organization_id, id),
    CONSTRAINT delivery_runs_dispatched CHECK (
        (status = 'planned') = (dispatched_at IS NULL)
        AND (dispatched_at IS NULL) = (dispatched_by IS NULL)
        AND (status = 'completed') = (completed_at IS NOT NULL))
);

CREATE INDEX delivery_runs_site_idx ON delivery_runs (organization_id, site_id, run_date DESC, number DESC);

CREATE TABLE delivery_run_stops (
    id                uuid                    PRIMARY KEY,
    organization_id   uuid                    NOT NULL,
    run_id            uuid                    NOT NULL,
    stop_no           integer                 NOT NULL CHECK (stop_no BETWEEN 1 AND 200),
    kind              delivery_stop_kind      NOT NULL,
    order_id          uuid,
    transfer_id       uuid,
    status            delivery_stop_status    NOT NULL DEFAULT 'pending',
    failure_reason    delivery_failure_reason,
    reason            text                    CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 500),
    received_by       text                    CHECK (received_by IS NULL
                                                     OR length(btrim(received_by)) BETWEEN 1 AND 100),
    delivered_on      date,
    -- [{line_no, delivered, returned, refused, damaged}] in sale units (orders).
    lines             jsonb                   NOT NULL DEFAULT '[]'::jsonb,
    recorded_by       uuid                    REFERENCES users (id),
    recorded_at       timestamptz,
    -- The signed delivery note or photo (G12): JPEG or PDF, up to 5 MiB.
    scan              bytea,
    scan_content_type text                    CHECK (scan_content_type IS NULL
                                                     OR scan_content_type IN ('image/jpeg', 'application/pdf')),
    scan_uploaded_by  uuid                    REFERENCES users (id),
    scan_uploaded_at  timestamptz,
    UNIQUE (run_id, stop_no),
    FOREIGN KEY (organization_id, run_id) REFERENCES delivery_runs (organization_id, id),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    FOREIGN KEY (organization_id, transfer_id) REFERENCES transfers (organization_id, id),
    CONSTRAINT delivery_run_stops_kind CHECK (
        (kind = 'order') = (order_id IS NOT NULL AND transfer_id IS NULL)
        AND (kind = 'transfer') = (transfer_id IS NOT NULL AND order_id IS NULL)),
    CONSTRAINT delivery_run_stops_outcome CHECK (
        (status = 'pending') = (recorded_at IS NULL AND recorded_by IS NULL)
        AND (status <> 'failed' OR failure_reason IS NOT NULL)
        AND (status = 'failed' OR failure_reason IS NULL)
        AND (status <> 'partly_delivered' OR reason IS NOT NULL)
        AND (status NOT IN ('delivered', 'partly_delivered') OR delivered_on IS NOT NULL)
        AND (failure_reason IS DISTINCT FROM 'other' OR reason IS NOT NULL)),
    CONSTRAINT delivery_run_stops_scan CHECK (
        (scan IS NULL) = (scan_content_type IS NULL)
        AND (scan IS NULL) = (scan_uploaded_at IS NULL)
        AND (scan IS NULL OR octet_length(scan) BETWEEN 1 AND 5242880))
);

-- An order or transfer waits on at most one stop.
CREATE UNIQUE INDEX delivery_run_stops_one_order
    ON delivery_run_stops (order_id) WHERE status = 'pending' AND order_id IS NOT NULL;
CREATE UNIQUE INDEX delivery_run_stops_one_transfer
    ON delivery_run_stops (transfer_id) WHERE status = 'pending' AND transfer_id IS NOT NULL;
CREATE INDEX delivery_run_stops_order_idx ON delivery_run_stops (organization_id, order_id);

-- What was delivered, and when: delivered value keeps counting against credit until a
-- customer balance dated on or after the delivery is recorded (G11).
CREATE TABLE sales_deliveries (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    order_id        uuid        NOT NULL,
    line_no         integer     NOT NULL,
    quantity        bigint      NOT NULL CHECK (quantity > 0),
    delivered_on    date        NOT NULL,
    stop_id         uuid        REFERENCES delivery_run_stops (id),
    recorded_by     uuid        NOT NULL REFERENCES users (id),
    recorded_at     timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (order_id, line_no) REFERENCES sales_order_lines (order_id, line_no)
);

CREATE INDEX sales_deliveries_order_idx ON sales_deliveries (organization_id, order_id);

CREATE TRIGGER sales_deliveries_no_update BEFORE UPDATE OR DELETE ON sales_deliveries
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER sales_deliveries_no_truncate BEFORE TRUNCATE ON sales_deliveries
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- ---------------------------------------------------------------------------
-- Rule 9 with delivery (G11): what is not yet delivered of every live order, plus what was
-- delivered after the customer's latest recorded balance.
-- ---------------------------------------------------------------------------

CREATE FUNCTION customer_open_orders_except(org uuid, customer uuid, except_order uuid)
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
              AND NOT EXISTS (
                  SELECT 1 FROM customer_balances b
                  WHERE b.organization_id = org AND b.customer_id = customer
                    AND b.as_of >= d.delivered_on)), 0)
    )::numeric(16,2)
$$;

CREATE OR REPLACE FUNCTION customer_open_orders(org uuid, customer uuid) RETURNS numeric
LANGUAGE sql STABLE AS $$
    SELECT customer_open_orders_except(org, customer, NULL)
$$;
