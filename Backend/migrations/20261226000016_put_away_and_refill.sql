-- Warehouse plan Phase 5: put-away and refill (plan sections 6, 10, 11.1 steps 4-5, 11.5).
--
-- * Storage rules (11.5 rules 2 and 3), by any route: a storage bin (zone types bulk, pick,
--   controlled and cold) takes in a cold-chain product only in the cold zone, a controlled
--   one only in the controlled zone, and nothing else there; a product whose temperature
--   limits are stricter than the zone's is refused. The zone limits are the organization's
--   storage settings (ambient maximum; cold minimum and maximum). Receiving, quarantine,
--   staging, dispatch and the other working zones are not storage, so released stock may go
--   straight to a dispatch lane.
-- * A bin marked `single_sku` never holds two SKUs (plan 10).
-- * Minimum and maximum per pick bin, and refill tasks: when a pick bin with a minimum falls
--   below it, Medina raises one refill task for it; never a second while one is open.
--   Stock taken for a refill may wait in the goods lift between halls.

-- Whether this SKU may be stored at this location; NULL when it may, else the reason.
CREATE FUNCTION storage_refusal(org uuid, sku uuid, loc uuid) RETURNS text
LANGUAGE sql STABLE AS $$
    SELECT CASE
        WHEN l.zone_type NOT IN ('bulk', 'pick', 'controlled', 'cold') THEN NULL
        WHEN COALESCE(pp.cold_chain, false) AND l.zone_type <> 'cold'
            THEN 'a cold-chain product is stored only in the cold zone'
        WHEN NOT COALESCE(pp.cold_chain, false) AND l.zone_type = 'cold'
            THEN 'the cold zone stores only cold-chain products'
        WHEN NOT COALESCE(pp.cold_chain, false) AND COALESCE(h.is_controlled, false)
             AND l.zone_type <> 'controlled'
            THEN 'a controlled product is stored only in the controlled zone'
        WHEN NOT COALESCE(h.is_controlled, false) AND l.zone_type = 'controlled'
            THEN 'the controlled zone stores only controlled products'
        WHEN h.storage_max_tenths_c IS NOT NULL
             AND h.storage_max_tenths_c < 10 * CASE WHEN l.zone_type = 'cold'
                                                     THEN c.storage_cold_max_c
                                                     ELSE c.storage_ambient_max_c END
            THEN 'the product must be kept cooler than this zone'
        WHEN h.storage_min_tenths_c IS NOT NULL AND l.zone_type = 'cold'
             AND h.storage_min_tenths_c > 10 * c.storage_cold_min_c
            THEN 'the product must be kept warmer than this zone'
    END
    FROM locations l
    JOIN skus s ON s.organization_id = l.organization_id AND s.id = sku
    LEFT JOIN product_profiles pp ON pp.organization_id = s.organization_id
                                 AND pp.product_id = s.product_id
    LEFT JOIN product_handling h ON h.organization_id = s.organization_id
                                AND h.product_id = s.product_id
    LEFT JOIN organization_compliance c ON c.organization_id = l.organization_id
    WHERE l.organization_id = org AND l.id = loc;
$$;

-- Kinds of posting that put stock on a shelf. Counts record what is there; reversals and
-- adjustments undo or correct; the rest stay in transit or staging, which are not storage.
CREATE FUNCTION check_storage_rules() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    broken text;
BEGIN
    IF NEW.kind::text NOT IN ('receipt', 'bin_move', 'transfer_receipt', 'pick_return',
                              'delivery_return') THEN
        RETURN NULL;
    END IF;
    SELECT storage_refusal(e.organization_id, e.sku_id, e.location_id) INTO broken
    FROM inventory_entries e
    WHERE e.posting_id = NEW.id AND e.quantity > 0
      AND storage_refusal(e.organization_id, e.sku_id, e.location_id) IS NOT NULL
    LIMIT 1;
    IF broken IS NULL AND EXISTS (
            SELECT 1 FROM inventory_entries e
            JOIN locations l ON l.id = e.location_id AND l.single_sku
            JOIN stock_balances b ON b.organization_id = e.organization_id
                                 AND b.location_id = e.location_id AND b.quantity > 0
            WHERE e.posting_id = NEW.id AND e.quantity > 0
            GROUP BY e.location_id HAVING count(DISTINCT b.sku_id) > 1) THEN
        broken := 'a one-product bin holds one SKU';
    END IF;
    IF broken IS NOT NULL THEN
        RAISE EXCEPTION '%', broken
            USING ERRCODE = 'check_violation', CONSTRAINT = 'inventory_postings_storage';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER inventory_postings_storage AFTER INSERT ON inventory_postings
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_storage_rules();

-- Minimum and maximum per pick bin (11.1 step 5), in the SKU's base units.
CREATE TABLE pick_bin_settings (
    organization_id uuid        NOT NULL,
    branch_id       uuid        NOT NULL,
    location_id     uuid        NOT NULL,
    sku_id          uuid        NOT NULL,
    min_units       bigint      NOT NULL CHECK (min_units >= 0),
    max_units       bigint      NOT NULL,
    version         integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    updated_by      uuid        NOT NULL REFERENCES users (id),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, location_id),
    FOREIGN KEY (organization_id, branch_id, location_id)
        REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    CONSTRAINT pick_bin_settings_range CHECK (max_units > min_units)
);

CREATE FUNCTION guard_pick_bin_setting() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    bin locations%ROWTYPE;
    refusal text;
BEGIN
    SELECT * INTO bin FROM locations WHERE id = NEW.location_id;
    IF bin.zone_code IS NULL OR bin.zone_type NOT IN ('pick', 'controlled', 'cold') THEN
        RAISE EXCEPTION 'a minimum and maximum are set on pick bins only'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'pick_bin_settings_pick_bin';
    END IF;
    IF bin.max_units IS NOT NULL AND NEW.max_units > bin.max_units THEN
        RAISE EXCEPTION 'the maximum is more than the bin holds (%)', bin.max_units
            USING ERRCODE = 'check_violation', CONSTRAINT = 'pick_bin_settings_fits';
    END IF;
    refusal := storage_refusal(NEW.organization_id, NEW.sku_id, NEW.location_id);
    IF refusal IS NOT NULL THEN
        RAISE EXCEPTION '%', refusal
            USING ERRCODE = 'check_violation', CONSTRAINT = 'pick_bin_settings_storage';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER pick_bin_settings_guard BEFORE INSERT OR UPDATE ON pick_bin_settings
    FOR EACH ROW EXECUTE FUNCTION guard_pick_bin_setting();

-- Warehouse tasks (plan 10). Phase 5 has refills; picking, checking, loading and counting
-- join later phases.
CREATE TABLE warehouse_tasks (
    id               uuid        PRIMARY KEY,
    organization_id  uuid        NOT NULL,
    branch_id        uuid        NOT NULL,
    kind             text        NOT NULL CHECK (kind IN ('refill')),
    status           text        NOT NULL DEFAULT 'open'
                                 CHECK (status IN ('open', 'in_lift', 'done', 'cancelled')),
    sku_id           uuid        NOT NULL,
    -- The pick bin to fill, and how much would bring it to its maximum when raised.
    to_location_id   uuid        NOT NULL,
    quantity         bigint      NOT NULL CHECK (quantity > 0),
    -- What was taken, from where, and through which lift.
    from_location_id uuid,
    lift_location_id uuid,
    batch_id         uuid,
    moved_quantity   bigint      CHECK (moved_quantity IS NULL OR moved_quantity > 0),
    -- Why a later lot was taken while an earlier one was there (11.1 step 5).
    lot_reason       text        CHECK (lot_reason IS NULL OR length(btrim(lot_reason)) BETWEEN 1 AND 500),
    take_posting_id  uuid        REFERENCES inventory_postings (id),
    place_posting_id uuid        REFERENCES inventory_postings (id),
    -- NULL: raised by Medina when the bin fell below its minimum.
    created_by       uuid        REFERENCES users (id),
    created_at       timestamptz NOT NULL DEFAULT now(),
    taken_by         uuid        REFERENCES users (id),
    taken_at         timestamptz,
    done_by          uuid        REFERENCES users (id),
    done_at          timestamptz,
    cancelled_by     uuid        REFERENCES users (id),
    cancel_reason    text        CHECK (cancel_reason IS NULL OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    version          integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, branch_id, to_location_id)
        REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, branch_id, from_location_id)
        REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, branch_id, lift_location_id)
        REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, sku_id, batch_id) REFERENCES batches (organization_id, sku_id, id),
    -- Open and cancelled tasks moved nothing; one taken for a refill has its first move.
    CONSTRAINT warehouse_tasks_taken CHECK (
        (status IN ('open', 'cancelled')) = (take_posting_id IS NULL)),
    CONSTRAINT warehouse_tasks_in_lift CHECK (
        status <> 'in_lift' OR (lift_location_id IS NOT NULL AND place_posting_id IS NULL)),
    CONSTRAINT warehouse_tasks_done CHECK (
        (status = 'done') = (done_by IS NOT NULL AND place_posting_id IS NOT NULL)),
    CONSTRAINT warehouse_tasks_cancelled CHECK (
        (status = 'cancelled') = (cancelled_by IS NOT NULL AND cancel_reason IS NOT NULL))
);

-- A low bin has one refill task at a time.
CREATE UNIQUE INDEX warehouse_tasks_one_open_refill ON warehouse_tasks (to_location_id)
    WHERE kind = 'refill' AND status IN ('open', 'in_lift');
CREATE INDEX warehouse_tasks_site_idx ON warehouse_tasks (organization_id, branch_id, status, created_at);

-- What a task is never changes; finished tasks never change; status moves forward only.
CREATE FUNCTION guard_warehouse_task() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'warehouse tasks are kept' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.kind <> OLD.kind OR NEW.sku_id <> OLD.sku_id OR NEW.to_location_id <> OLD.to_location_id
       OR NEW.branch_id <> OLD.branch_id OR NEW.quantity <> OLD.quantity
       OR NEW.created_by IS DISTINCT FROM OLD.created_by OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'what a task is never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status IN ('done', 'cancelled')
       OR NOT (OLD.status, NEW.status) IN (('open', 'in_lift'), ('open', 'done'),
                                           ('open', 'cancelled'), ('in_lift', 'done')) THEN
        RAISE EXCEPTION 'a % task cannot become %', OLD.status, NEW.status
            USING ERRCODE = 'check_violation', CONSTRAINT = 'warehouse_tasks_status';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER warehouse_tasks_guard BEFORE UPDATE OR DELETE ON warehouse_tasks
    FOR EACH ROW EXECUTE FUNCTION guard_warehouse_task();

-- Raises the refill task of a pick bin that is below its minimum, unless one is open.
CREATE FUNCTION raise_refill_task(org uuid, loc uuid) RETURNS void
LANGUAGE sql AS $$
    INSERT INTO warehouse_tasks (id, organization_id, branch_id, kind, sku_id, to_location_id,
                                 quantity)
    SELECT gen_random_uuid(), s.organization_id, s.branch_id, 'refill', s.sku_id,
           s.location_id, s.max_units - h.on_hand
    FROM pick_bin_settings s
    JOIN locations l ON l.id = s.location_id AND l.active
    CROSS JOIN LATERAL (
        SELECT COALESCE(sum(b.quantity), 0) AS on_hand FROM stock_balances b
        WHERE b.organization_id = s.organization_id AND b.location_id = s.location_id
          AND b.sku_id = s.sku_id AND b.bucket = 'available') h
    WHERE s.organization_id = org AND s.location_id = loc AND h.on_hand < s.min_units
    ON CONFLICT (to_location_id) WHERE kind = 'refill' AND status IN ('open', 'in_lift')
    DO NOTHING;
$$;

-- After any posting that takes stock from a pick bin, by any route.
CREATE FUNCTION raise_refill_tasks() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    loc uuid;
BEGIN
    FOR loc IN
        SELECT DISTINCT e.location_id FROM inventory_entries e
        JOIN pick_bin_settings s ON s.organization_id = e.organization_id
                                AND s.location_id = e.location_id
        WHERE e.posting_id = NEW.id AND e.quantity < 0
    LOOP
        PERFORM raise_refill_task(NEW.organization_id, loc);
    END LOOP;
    RETURN NULL;
END $$;

CREATE CONSTRAINT TRIGGER inventory_postings_refill AFTER INSERT ON inventory_postings
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION raise_refill_tasks();
