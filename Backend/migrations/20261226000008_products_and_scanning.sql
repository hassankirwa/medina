-- Warehouse plan Phase 3: products and scanning (plan sections 10, 11 and 13).
--
-- * `product_handling`: what the warehouse needs to know about a product beyond its profile.
--   The profile's cold-chain field stays where it is (plan 10). `is_controlled` is NULL until
--   a pharmacist has decided (D22); temperature limits are whole tenths of a degree Celsius
--   and are never filled in by Medina (plan 0.7: no hard-coded temperature limits).
--   Look-alike products share a group name typed by the pharmacist.
-- * `sku_pack_levels`: which of a SKU's approved units is its pack, case and pallet. Each
--   level's GTIN is the approved barcode on that unit; packs per case and per pallet come
--   from the units' conversions. Nothing is stored twice.
-- * `scan_events`: every scan, accepted or refused, with the parsed fields and what an EPCIS
--   2.0 event needs later (plan 3: event time and offset, site GLN, business step,
--   disposition, GTIN, lot, serial, SSCC). Append-only. One row per idempotency key.
-- * The ledger's `bin_move` kind (migration 20261226000007) gets its rules.
-- * Two permissions (plan 13): moving stock by scan (supervisor, warehouse, branch), and the
--   pharmacist's product flags (pharmacist / QA and supervisor).

INSERT INTO permissions (code, scope, description) VALUES
    ('warehouse.stock.move', 'branch',
     'Move stock between the site''s locations by scanning'),
    ('warehouse.products.flag', 'organization',
     'Mark products as controlled, look-alike or slow-moving and set their storage temperature limits');

-- Plan 13, "Receive, move, pick, load": supervisor, warehouse and branch staff; not the admin.
-- "Controlled drugs": pharmacist / QA and supervisor. The super administrator receives both
-- through the trigger of migration 20261205000001.
INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('branch_manager', 'warehouse.stock.move'),
    ('warehouse_operator', 'warehouse.stock.move'),
    ('branch_operator', 'warehouse.stock.move'),
    ('quality_officer', 'warehouse.products.flag'),
    ('branch_manager', 'warehouse.products.flag');

CREATE TABLE product_handling (
    organization_id      uuid        NOT NULL,
    product_id           uuid        NOT NULL,
    -- NULL: nobody has decided yet (the gaps report lists it).
    is_controlled        boolean,
    -- Tenths of a degree Celsius: 20 is 2.0 °C. Both or neither.
    storage_min_tenths_c smallint    CHECK (storage_min_tenths_c BETWEEN -500 AND 700),
    storage_max_tenths_c smallint    CHECK (storage_max_tenths_c BETWEEN -500 AND 700),
    lookalike_group      text        CHECK (lookalike_group IS NULL
                                            OR (length(lookalike_group) BETWEEN 1 AND 60
                                                AND lookalike_group = btrim(lookalike_group))),
    lookalike_key        text        GENERATED ALWAYS AS
                                         (lower(regexp_replace(lookalike_group, '\s+', ' ', 'g'))) STORED,
    slow_mover           boolean     NOT NULL DEFAULT false,
    version              integer     NOT NULL CHECK (version > 0),
    updated_by           uuid        NOT NULL REFERENCES users (id),
    updated_at           timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, product_id),
    FOREIGN KEY (organization_id, product_id) REFERENCES products (organization_id, id),
    CONSTRAINT product_handling_limits_together
        CHECK ((storage_min_tenths_c IS NULL) = (storage_max_tenths_c IS NULL)),
    CONSTRAINT product_handling_limits_order
        CHECK (storage_min_tenths_c IS NULL OR storage_min_tenths_c < storage_max_tenths_c)
);

CREATE INDEX product_handling_lookalike_idx
    ON product_handling (organization_id, lookalike_key) WHERE lookalike_key IS NOT NULL;

CREATE TABLE sku_pack_levels (
    organization_id  uuid        NOT NULL,
    sku_id           uuid        NOT NULL,
    pack_unit_code   text        NOT NULL,
    case_unit_code   text,
    pallet_unit_code text,
    version          integer     NOT NULL CHECK (version > 0),
    updated_by       uuid        NOT NULL REFERENCES users (id),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, sku_id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, pack_unit_code) REFERENCES inventory_units (organization_id, code),
    FOREIGN KEY (organization_id, case_unit_code) REFERENCES inventory_units (organization_id, code),
    FOREIGN KEY (organization_id, pallet_unit_code) REFERENCES inventory_units (organization_id, code),
    CONSTRAINT sku_pack_levels_distinct CHECK (
        pack_unit_code IS DISTINCT FROM case_unit_code
        AND pack_unit_code IS DISTINCT FROM pallet_unit_code
        AND (case_unit_code IS NULL OR case_unit_code IS DISTINCT FROM pallet_unit_code))
);

CREATE TABLE scan_events (
    id                uuid        PRIMARY KEY,
    organization_id   uuid        NOT NULL REFERENCES organizations (id),
    branch_id         uuid        NOT NULL,
    user_id           uuid        NOT NULL REFERENCES users (id),
    device            text        CHECK (device IS NULL OR length(btrim(device)) BETWEEN 1 AND 100),
    -- As the scanner sent it (group separators kept) or as typed.
    raw               text        NOT NULL CHECK (length(raw) BETWEEN 1 AND 200),
    entry             text        NOT NULL CHECK (entry IN ('scanned', 'typed')),
    action            text        NOT NULL CHECK (action IN ('identify', 'move')),
    -- What the code turned out to be.
    code_kind         text        NOT NULL CHECK (code_kind IN ('gs1', 'gtin', 'location', 'barcode', 'unknown')),
    result            text        NOT NULL CHECK (result IN ('accepted', 'refused')),
    refusal_code      text        CHECK (refusal_code IS NULL OR refusal_code ~ '^[A-Z][A-Z_]{1,39}$'),
    refusal_message   text        CHECK (refusal_message IS NULL OR length(refusal_message) BETWEEN 1 AND 500),
    -- Parsed fields.
    gtin              text        CHECK (gtin IS NULL OR gtin ~ '^[0-9]{14}$'),
    lot               text        CHECK (lot IS NULL OR length(lot) BETWEEN 1 AND 20),
    expiry_printed    text        CHECK (expiry_printed IS NULL OR expiry_printed ~ '^[0-9]{6}$'),
    expires_on        date,
    serial            text        CHECK (serial IS NULL OR length(serial) BETWEEN 1 AND 20),
    sscc              text        CHECK (sscc IS NULL OR sscc ~ '^[0-9]{18}$'),
    -- What it resolved to.
    sku_id            uuid,
    unit_code         text,
    batch_id          uuid,
    location_id       uuid,
    -- A move: from where, to where, how much (in `unit_code`), and the posting it made.
    from_location_id  uuid,
    to_location_id    uuid,
    quantity          bigint      CHECK (quantity IS NULL OR quantity > 0),
    posting_id        uuid        REFERENCES inventory_postings (id),
    -- EPCIS 2.0 (plan 3): filled now so the Phase 9 adapter has what it needs.
    event_time        timestamptz NOT NULL DEFAULT now(),
    event_offset      text        NOT NULL CHECK (event_offset ~ '^[+-][0-9]{2}:[0-9]{2}$'),
    site_gln          text        CHECK (site_gln IS NULL OR site_gln ~ '^[0-9]{13}$'),
    business_step     text        CHECK (business_step IS NULL OR business_step ~ '^[a-z_]{1,40}$'),
    disposition       text        CHECK (disposition IS NULL OR disposition ~ '^[a-z_]{1,40}$'),
    idempotency_key   text        NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 255),
    created_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, idempotency_key),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, location_id) REFERENCES locations (organization_id, id),
    FOREIGN KEY (organization_id, from_location_id) REFERENCES locations (organization_id, id),
    FOREIGN KEY (organization_id, to_location_id) REFERENCES locations (organization_id, id),
    CONSTRAINT scan_events_refusal_together CHECK (
        (result = 'refused') = (refusal_code IS NOT NULL)
        AND (refusal_code IS NULL) = (refusal_message IS NULL)),
    CONSTRAINT scan_events_move_posted CHECK (
        posting_id IS NULL OR (action = 'move' AND result = 'accepted'))
);

CREATE INDEX scan_events_branch_time_idx ON scan_events (organization_id, branch_id, event_time DESC);
CREATE INDEX scan_events_sku_idx ON scan_events (organization_id, sku_id) WHERE sku_id IS NOT NULL;

-- A scan is evidence (plan 0.7: never edit or delete history).
CREATE TRIGGER scan_events_no_change BEFORE UPDATE OR DELETE ON scan_events
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER scan_events_not_truncated BEFORE TRUNCATE ON scan_events
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- Ledger rules with the bin move: it keeps the quantity of each SKU, batch and status, and
-- stays out of transit and dispatch staging. (Earlier rules unchanged.)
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
    ELSIF NEW.kind = 'bin_move' AND EXISTS (
            SELECT 1 FROM inventory_entries WHERE posting_id = NEW.id
            GROUP BY sku_id, batch_id, bucket HAVING sum(quantity) <> 0) THEN
        broken := 'a bin move keeps the quantity of each SKU, batch and status';
    ELSIF NEW.kind IN ('receipt', 'issue', 'bucket_move', 'count', 'bin_move') AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id AND l.location_type = 'transit') THEN
        broken := 'stock in transit moves only by transfers and adjustments';
    ELSIF NEW.kind IN ('receipt', 'issue', 'bucket_move', 'transfer_dispatch', 'transit_release',
                       'transfer_receipt', 'count', 'bin_move') AND EXISTS (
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
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id AND kind = 'count') THEN
        broken := 'a count posting is not reversed; a new count corrects it';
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
