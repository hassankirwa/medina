-- Warehouse plan Phase 4: receiving, quarantine and QA (plan sections 8, 11.1 steps 1-3,
-- 11.6 "Receiving", D6, D19, D22).
--
-- * Stock statuses: the changes plan section 8 allows, as a table the ledger checks on every
--   bucket move. Stock leaves quarantine or hold for sale, or is rejected, only through a
--   quality decision. Each zone type takes in only its statuses (plan section 6, "Stock
--   allowed"), on receipts and bin moves; locations from before Phase 2 (`unsorted`) take
--   anything, so UAT stock and flows are untouched.
-- * Quality decisions: anyone who drafted or posted the receipt never decides (D22). Holds may
--   go to `on_hold`; stock on hold is later released or rejected. At a site with the
--   `receiving_qa` flag, a release or a rejection is a `quality_review` (the checklist of
--   11.1 step 3) that a second person confirms; a cold-chain product is never released
--   without a passed temperature logger, and a short-dated lot waits for buying.
-- * Handling units: pallets and cases by SSCC, with their contents per lot (a mixed-lot
--   pallet is one content line per lot). Contents follow the draft receipt by order line and
--   lot, so editing a draft never breaks them; posting checks they fit.
-- * Receiving exceptions (11.6): unknown or unordered items, too many, damaged, short expiry
--   and temperature, for buying or QA to decide.
-- * Controlled deliveries: two people count (a witness other than whoever drafted or posts
--   the receipt confirms the draft as it stands).
-- * A permission for the second QA person (plan 13: pharmacist / QA, supervisor).

INSERT INTO permissions (code, scope, description) VALUES
    ('inventory.quality.confirm', 'branch',
     'Confirm, as the second person, a quality release or rejection someone else signed');

-- Plan 13, "Release or reject": pharmacist / QA yes, supervisor as second person. Being an
-- admin gives no right to release stock.
INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('quality_officer', 'inventory.quality.confirm'),
    ('receiving_verifier', 'inventory.quality.confirm'),
    ('branch_manager', 'inventory.quality.confirm');

-- Plan section 8 at bucket level (D19). Picked, ready to ship and in transit are locations and
-- handling unit statuses, not buckets. Rejected, expired, recalled and suspected fake stock
-- leaves only by destruction or return to the supplier (an issue or adjustment), never by a
-- bucket move.
CREATE TABLE stock_status_transitions (
    from_bucket stock_bucket NOT NULL,
    to_bucket   stock_bucket NOT NULL,
    PRIMARY KEY (from_bucket, to_bucket),
    CHECK (from_bucket <> to_bucket)
);

INSERT INTO stock_status_transitions (from_bucket, to_bucket)
SELECT f::stock_bucket, t::stock_bucket FROM (VALUES
    ('quarantine', 'available'), ('quarantine', 'on_hold'), ('quarantine', 'damaged'),
    ('quarantine', 'expired'), ('quarantine', 'rejected'), ('quarantine', 'recalled'),
    ('quarantine', 'suspected_fake'),
    ('available', 'on_hold'), ('available', 'damaged'), ('available', 'expired'),
    ('available', 'recalled'), ('available', 'suspected_fake'),
    ('on_hold', 'available'), ('on_hold', 'damaged'), ('on_hold', 'rejected'),
    ('on_hold', 'expired'), ('on_hold', 'recalled'), ('on_hold', 'suspected_fake'),
    ('damaged', 'available'), ('damaged', 'on_hold'), ('damaged', 'rejected'),
    ('damaged', 'expired'), ('damaged', 'recalled'), ('damaged', 'suspected_fake'),
    ('returned', 'available'), ('returned', 'on_hold'), ('returned', 'damaged'),
    ('returned', 'rejected'), ('returned', 'expired'), ('returned', 'recalled'),
    ('returned', 'suspected_fake')
) AS v (f, t);

-- What a zone may take in (plan section 6). `unsorted` is every location from before Phase 2.
CREATE FUNCTION zone_holds(zone text, bucket stock_bucket) RETURNS boolean
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT CASE zone
        WHEN 'unsorted' THEN true
        WHEN 'receiving' THEN bucket IN ('quarantine', 'on_hold', 'damaged')
        WHEN 'quarantine' THEN bucket IN ('quarantine', 'on_hold', 'damaged')
        WHEN 'cold' THEN bucket IN ('available', 'quarantine', 'on_hold', 'damaged')
        WHEN 'hold' THEN bucket IN ('quarantine', 'on_hold', 'damaged')
        WHEN 'returns' THEN bucket IN ('returned', 'on_hold', 'damaged')
        WHEN 'blocked' THEN bucket IN ('rejected', 'expired', 'recalled', 'suspected_fake', 'damaged')
        ELSE bucket = 'available'
    END;
$$;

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
    ELSIF NEW.kind = 'bucket_move' AND EXISTS (
            SELECT 1 FROM inventory_entries f
            JOIN inventory_entries t ON t.posting_id = f.posting_id
                 AND t.location_id = f.location_id AND t.sku_id = f.sku_id
                 AND t.batch_id = f.batch_id
            WHERE f.posting_id = NEW.id AND f.quantity < 0 AND t.quantity > 0
              AND NOT EXISTS (SELECT 1 FROM stock_status_transitions s
                              WHERE s.from_bucket = f.bucket AND s.to_bucket = t.bucket)) THEN
        broken := 'a stock status changes only as plan section 8 allows';
    ELSIF NEW.kind = 'bucket_move' AND EXISTS (
            SELECT 1 FROM inventory_entries f
            JOIN inventory_entries t ON t.posting_id = f.posting_id
                 AND t.location_id = f.location_id AND t.sku_id = f.sku_id
                 AND t.batch_id = f.batch_id
            WHERE f.posting_id = NEW.id AND f.quantity < 0 AND t.quantity > 0
              AND f.bucket IN ('quarantine', 'on_hold') AND t.bucket IN ('available', 'rejected'))
          AND NOT EXISTS (SELECT 1 FROM quality_decisions d WHERE d.posting_id = NEW.id) THEN
        broken := 'stock leaves quarantine or hold for sale or rejection only by a quality decision';
    ELSIF NEW.kind IN ('receipt', 'bin_move') AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id AND e.quantity > 0
              AND NOT zone_holds(l.zone_type, e.bucket)) THEN
        broken := 'a zone takes in only the stock statuses plan section 6 allows';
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

-- Whether the site runs the Phase 4 receiving and QA flow.
CREATE FUNCTION site_flag_on(site uuid, name text) RETURNS boolean
LANGUAGE sql STABLE STRICT AS $$
    SELECT COALESCE((SELECT enabled FROM site_feature_flags
                     WHERE branch_id = site AND flag = name), false);
$$;

-- The product of a receipt line is cold-chain (its profile), or controlled (the pharmacist's
-- flag; NULL until decided).
CREATE FUNCTION receipt_line_product(receipt uuid, line smallint,
                                     OUT cold boolean, OUT controlled boolean)
LANGUAGE sql STABLE AS $$
    SELECT COALESCE(pp.cold_chain, false), COALESCE(h.is_controlled, false)
    FROM goods_receipt_lines r
    JOIN purchase_order_lines ol
      ON ol.purchase_order_id = r.purchase_order_id AND ol.line_no = r.order_line_no
    JOIN skus s ON s.id = ol.sku_id
    LEFT JOIN product_profiles pp
      ON pp.organization_id = s.organization_id AND pp.product_id = s.product_id
    LEFT JOIN product_handling h
      ON h.organization_id = s.organization_id AND h.product_id = s.product_id
    WHERE r.goods_receipt_id = receipt AND r.line_no = line;
$$;

-- Quality decisions: from quarantine, or from hold; a hold may go to `on_hold`; a rejection
-- goes to `rejected`; a decision confirmed from a review names it.
ALTER TABLE quality_decisions
    ADD COLUMN from_bucket stock_bucket NOT NULL DEFAULT 'quarantine'
        CHECK (from_bucket IN ('quarantine', 'on_hold')),
    ADD COLUMN review_id uuid UNIQUE,
    DROP CONSTRAINT quality_decisions_bucket,
    ADD CONSTRAINT quality_decisions_bucket CHECK (
        (outcome = 'release' AND bucket = 'available')
        OR (outcome = 'hold' AND bucket IN ('damaged', 'expired', 'on_hold')
            AND from_bucket = 'quarantine')
        OR (outcome = 'reject' AND bucket = 'rejected')),
    DROP CONSTRAINT quality_decisions_hold_reason,
    ADD CONSTRAINT quality_decisions_hold_reason CHECK (outcome = 'release' OR reason IS NOT NULL);

-- The release or rejection one person signs, with the checklist of plan 11.1 step 3, and a
-- second person confirms (or refuses). The person who signed may withdraw it while pending.
CREATE TABLE quality_reviews (
    id                  uuid            PRIMARY KEY,
    organization_id     uuid            NOT NULL,
    branch_id           uuid            NOT NULL,
    goods_receipt_id    uuid            NOT NULL,
    receipt_line_no     smallint        NOT NULL,
    outcome             quality_outcome NOT NULL CHECK (outcome IN ('release', 'reject')),
    from_bucket         stock_bucket    NOT NULL DEFAULT 'quarantine'
                                        CHECK (from_bucket IN ('quarantine', 'on_hold')),
    quantity            bigint          NOT NULL CHECK (quantity > 0),
    unit_code           text            NOT NULL,
    base_quantity       bigint          NOT NULL CHECK (base_quantity > 0),
    reason              text            CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 500),
    -- Plan 11.1 step 3.
    damage_ok           boolean         NOT NULL,
    paperwork_ok        boolean         NOT NULL,
    supplier_licence_ok boolean         NOT NULL,
    recall_checked      boolean         NOT NULL,
    cold_logger         text            CHECK (cold_logger IN ('pass', 'fail')),
    cold_reading        text            CHECK (cold_reading IS NULL OR length(btrim(cold_reading)) BETWEEN 1 AND 200),
    status              text            NOT NULL DEFAULT 'pending'
                                        CHECK (status IN ('pending', 'confirmed', 'refused', 'withdrawn')),
    reviewed_by         uuid            NOT NULL REFERENCES users (id),
    reviewed_at         timestamptz     NOT NULL DEFAULT now(),
    closed_by           uuid            REFERENCES users (id),
    closed_at           timestamptz,
    close_note          text            CHECK (close_note IS NULL OR length(btrim(close_note)) BETWEEN 1 AND 500),
    decision_id         uuid            UNIQUE REFERENCES quality_decisions (id),
    version             integer         NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id),
    FOREIGN KEY (goods_receipt_id, receipt_line_no) REFERENCES goods_receipt_lines (goods_receipt_id, line_no),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT quality_reviews_reject_reason CHECK (outcome = 'release' OR reason IS NOT NULL),
    CONSTRAINT quality_reviews_closed CHECK (
        (status = 'pending') = (closed_by IS NULL AND closed_at IS NULL)),
    CONSTRAINT quality_reviews_confirmed CHECK ((status = 'confirmed') = (decision_id IS NOT NULL)),
    CONSTRAINT quality_reviews_refusal_note CHECK (status <> 'refused' OR close_note IS NOT NULL),
    CONSTRAINT quality_reviews_two_people CHECK (
        closed_by IS NULL OR (status = 'withdrawn') = (closed_by = reviewed_by))
);

ALTER TABLE quality_decisions
    ADD CONSTRAINT quality_decisions_review_fk FOREIGN KEY (review_id) REFERENCES quality_reviews (id);

-- One review waits at a time for a line's stock in quarantine, and one for its stock on hold.
CREATE UNIQUE INDEX quality_reviews_one_pending
    ON quality_reviews (goods_receipt_id, receipt_line_no, from_bucket) WHERE status = 'pending';
CREATE INDEX quality_reviews_branch_idx ON quality_reviews (organization_id, branch_id, status);

-- Receiving exceptions (plan 11.6). `short_expiry` and `damaged` name a posted receipt line;
-- the others may name no product Medina knows.
CREATE TABLE receiving_exceptions (
    id                uuid        PRIMARY KEY,
    organization_id   uuid        NOT NULL,
    branch_id         uuid        NOT NULL,
    purchase_order_id uuid        NOT NULL,
    goods_receipt_id  uuid,
    receipt_line_no   smallint,
    kind              text        NOT NULL CHECK (kind IN (
        'unknown_item', 'not_on_order', 'over_delivery', 'damaged', 'short_expiry', 'temperature')),
    raw               text        CHECK (raw IS NULL OR length(raw) BETWEEN 1 AND 200),
    gtin              text        CHECK (gtin IS NULL OR gtin ~ '^[0-9]{14}$'),
    sku_id            uuid,
    lot_number        text        CHECK (lot_number IS NULL OR length(lot_number) BETWEEN 1 AND 100),
    expires_on        date,
    quantity          bigint      CHECK (quantity IS NULL OR quantity > 0),
    unit_code         text,
    note              text        CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 1000),
    -- Where the photo is kept (plan 11.6: damaged, with a photo); Medina stores no file yet.
    photo_ref         text        CHECK (photo_ref IS NULL OR length(btrim(photo_ref)) BETWEEN 1 AND 500),
    -- Where the goods were put aside (`UNEX`).
    location_id       uuid,
    status            text        NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'resolved')),
    resolution        text        CHECK (resolution IN (
        'return_to_supplier', 'accept', 'order_amended', 'destroy')),
    resolution_note   text        CHECK (resolution_note IS NULL OR length(btrim(resolution_note)) BETWEEN 1 AND 1000),
    resolved_by       uuid        REFERENCES users (id),
    resolved_at       timestamptz,
    created_by        uuid        NOT NULL REFERENCES users (id),
    created_at        timestamptz NOT NULL DEFAULT now(),
    version           integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, purchase_order_id) REFERENCES purchase_orders (organization_id, id),
    FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, branch_id, location_id) REFERENCES locations (organization_id, branch_id, id),
    CONSTRAINT receiving_exceptions_resolved CHECK (
        (status = 'resolved') = (resolution IS NOT NULL AND resolved_by IS NOT NULL
                                 AND resolved_at IS NOT NULL)),
    CONSTRAINT receiving_exceptions_line CHECK (
        kind NOT IN ('short_expiry', 'damaged')
        OR (goods_receipt_id IS NOT NULL AND receipt_line_no IS NOT NULL)),
    CONSTRAINT receiving_exceptions_short_expiry_accept CHECK (
        kind <> 'short_expiry' OR resolution IS NULL
        OR resolution IN ('accept', 'return_to_supplier'))
);

CREATE UNIQUE INDEX receiving_exceptions_one_short_expiry
    ON receiving_exceptions (goods_receipt_id, receipt_line_no) WHERE kind = 'short_expiry';
CREATE INDEX receiving_exceptions_open_idx
    ON receiving_exceptions (organization_id, branch_id, created_at DESC) WHERE status = 'open';
CREATE INDEX receiving_exceptions_receipt_idx
    ON receiving_exceptions (organization_id, goods_receipt_id);

-- Resolved exceptions never change; what was reported never changes.
CREATE FUNCTION guard_receiving_exception() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'receiving exceptions are kept' USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status = 'resolved' THEN
        RAISE EXCEPTION 'a resolved receiving exception never changes'
            USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.branch_id, NEW.purchase_order_id, NEW.goods_receipt_id,
        NEW.receipt_line_no, NEW.kind, NEW.raw, NEW.gtin, NEW.sku_id, NEW.lot_number,
        NEW.expires_on, NEW.quantity, NEW.unit_code, NEW.created_by, NEW.created_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.branch_id, OLD.purchase_order_id, OLD.goods_receipt_id,
        OLD.receipt_line_no, OLD.kind, OLD.raw, OLD.gtin, OLD.sku_id, OLD.lot_number,
        OLD.expires_on, OLD.quantity, OLD.unit_code, OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'what was reported at receiving never changes'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER receiving_exceptions_guard BEFORE UPDATE OR DELETE ON receiving_exceptions
    FOR EACH ROW EXECUTE FUNCTION guard_receiving_exception();

-- Pallets and cases (plan 10). A supplier's SSCC is kept as scanned; Medina's own SSCCs come
-- later (Phase 6, packing). Once received, a unit has one location.
CREATE TABLE handling_units (
    id               uuid        PRIMARY KEY,
    organization_id  uuid        NOT NULL,
    branch_id        uuid        NOT NULL,
    sscc             text        NOT NULL CHECK (sscc ~ '^[0-9]{18}$'),
    kind             text        NOT NULL CHECK (kind IN ('pallet', 'case')),
    issuer           text        NOT NULL CHECK (issuer IN ('supplier', 'medina')),
    status           text        NOT NULL DEFAULT 'receiving'
                                 CHECK (status IN ('receiving', 'received', 'emptied')),
    goods_receipt_id uuid,
    location_id      uuid,
    parent_id        uuid,
    sealed           boolean     NOT NULL DEFAULT true,
    created_by       uuid        NOT NULL REFERENCES users (id),
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    version          integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, sscc),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id),
    FOREIGN KEY (organization_id, branch_id, location_id) REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, parent_id) REFERENCES handling_units (organization_id, id),
    CONSTRAINT handling_units_one_location CHECK (status = 'receiving' OR location_id IS NOT NULL),
    CONSTRAINT handling_units_not_own_parent CHECK (parent_id IS DISTINCT FROM id)
);

CREATE INDEX handling_units_receipt_idx ON handling_units (organization_id, goods_receipt_id);

-- One line per order line and lot: a mixed-lot pallet has a line for each lot.
CREATE TABLE handling_unit_contents (
    handling_unit_id uuid     NOT NULL REFERENCES handling_units (id),
    line_no          smallint NOT NULL CHECK (line_no BETWEEN 1 AND 500),
    organization_id  uuid     NOT NULL,
    purchase_order_id uuid    NOT NULL,
    order_line_no    smallint NOT NULL,
    lot_number       text     NOT NULL CHECK (length(lot_number) BETWEEN 1 AND 100),
    expires_on       date     NOT NULL,
    -- In the order line's unit.
    quantity         bigint   NOT NULL CHECK (quantity > 0),
    serials          text[]   NOT NULL DEFAULT '{}',
    PRIMARY KEY (handling_unit_id, line_no),
    FOREIGN KEY (purchase_order_id, order_line_no) REFERENCES purchase_order_lines (purchase_order_id, line_no)
);

CREATE UNIQUE INDEX handling_unit_contents_one_per_lot
    ON handling_unit_contents (handling_unit_id, order_line_no, batch_lot_key(lot_number));

-- Contents change only while the unit is being received.
CREATE FUNCTION guard_handling_unit_contents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (SELECT status FROM handling_units
        WHERE id = COALESCE(NEW.handling_unit_id, OLD.handling_unit_id)) <> 'receiving' THEN
        RAISE EXCEPTION 'a received pallet or case keeps its contents'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN COALESCE(NEW, OLD);
END $$;

CREATE TRIGGER handling_unit_contents_guard BEFORE INSERT OR UPDATE OR DELETE ON handling_unit_contents
    FOR EACH ROW EXECUTE FUNCTION guard_handling_unit_contents();

-- Controlled deliveries: a second person counts (plan 11.6). The witness confirms the draft as
-- it stands; any later edit needs a new count.
CREATE TABLE goods_receipt_witnesses (
    goods_receipt_id uuid        PRIMARY KEY,
    organization_id  uuid        NOT NULL,
    receipt_version  integer     NOT NULL CHECK (receipt_version > 0),
    witnessed_by     uuid        NOT NULL REFERENCES users (id),
    witnessed_at     timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id)
);

-- Posting a receipt at a site with the flag: controlled lines need the witness, who neither
-- drafted nor posts it, on the version posted.
CREATE FUNCTION check_receipt_witness() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF site_flag_on(NEW.branch_id, 'receiving_qa')
       AND EXISTS (SELECT 1 FROM goods_receipt_lines r
                   WHERE r.goods_receipt_id = NEW.id
                     AND (receipt_line_product(r.goods_receipt_id, r.line_no)).controlled)
       AND NOT EXISTS (SELECT 1 FROM goods_receipt_witnesses w
                       WHERE w.goods_receipt_id = NEW.id AND w.receipt_version = OLD.version
                         AND w.witnessed_by NOT IN (NEW.posted_by, OLD.created_by)) THEN
        RAISE EXCEPTION 'a controlled delivery is counted by two people'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'goods_receipts_controlled_witness';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER goods_receipts_controlled_witness BEFORE UPDATE OF status ON goods_receipts
    FOR EACH ROW WHEN (OLD.status = 'draft' AND NEW.status = 'posted')
    EXECUTE FUNCTION check_receipt_witness();

-- A review is signed by someone who neither drafted nor posted the receipt; a release passes
-- the checklist, a cold-chain product has a passed logger, and a short-dated lot has buying's
-- acceptance.
CREATE FUNCTION guard_quality_review() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    receipt goods_receipts%ROWTYPE;
    product record;
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'quality reviews are kept' USING ERRCODE = 'check_violation';
    END IF;
    SELECT * INTO receipt FROM goods_receipts WHERE id = NEW.goods_receipt_id;
    IF TG_OP = 'INSERT' THEN
        IF receipt.status IS DISTINCT FROM 'posted' THEN
            RAISE EXCEPTION 'only a posted goods receipt is reviewed'
                USING ERRCODE = 'check_violation';
        END IF;
        IF NEW.branch_id IS DISTINCT FROM receipt.branch_id THEN
            RAISE EXCEPTION 'a quality review is made at the receipt''s site'
                USING ERRCODE = 'check_violation';
        END IF;
        IF NEW.reviewed_by IN (receipt.posted_by, receipt.created_by) THEN
            RAISE EXCEPTION 'whoever drafted or posted a receipt does not review it'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'quality_reviews_not_receiver';
        END IF;
        IF NEW.outcome = 'release' THEN
            IF NOT (NEW.damage_ok AND NEW.paperwork_ok AND NEW.supplier_licence_ok
                    AND NEW.recall_checked) THEN
                RAISE EXCEPTION 'a release passes every check of the list'
                    USING ERRCODE = 'check_violation', CONSTRAINT = 'quality_reviews_checklist';
            END IF;
            product := receipt_line_product(NEW.goods_receipt_id, NEW.receipt_line_no);
            IF NEW.cold_logger IS DISTINCT FROM 'pass'
               AND (product.cold OR NEW.cold_logger = 'fail') THEN
                RAISE EXCEPTION 'a cold-chain delivery is released only with a passed temperature logger'
                    USING ERRCODE = 'check_violation', CONSTRAINT = 'quality_reviews_cold_logger';
            END IF;
            IF EXISTS (SELECT 1 FROM receiving_exceptions x
                       WHERE x.goods_receipt_id = NEW.goods_receipt_id
                         AND x.receipt_line_no = NEW.receipt_line_no
                         AND x.kind = 'short_expiry'
                         AND x.resolution IS DISTINCT FROM 'accept') THEN
                RAISE EXCEPTION 'a short-dated lot is released only once buying accepts it'
                    USING ERRCODE = 'check_violation', CONSTRAINT = 'quality_reviews_short_expiry';
            END IF;
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.status <> 'pending' THEN
        RAISE EXCEPTION 'a closed quality review never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.branch_id, NEW.goods_receipt_id, NEW.receipt_line_no,
        NEW.outcome, NEW.from_bucket, NEW.quantity, NEW.unit_code, NEW.base_quantity, NEW.reason,
        NEW.damage_ok, NEW.paperwork_ok, NEW.supplier_licence_ok, NEW.recall_checked,
        NEW.cold_logger, NEW.cold_reading, NEW.reviewed_by, NEW.reviewed_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.branch_id, OLD.goods_receipt_id, OLD.receipt_line_no,
        OLD.outcome, OLD.from_bucket, OLD.quantity, OLD.unit_code, OLD.base_quantity, OLD.reason,
        OLD.damage_ok, OLD.paperwork_ok, OLD.supplier_licence_ok, OLD.recall_checked,
        OLD.cold_logger, OLD.cold_reading, OLD.reviewed_by, OLD.reviewed_at) THEN
        RAISE EXCEPTION 'what a reviewer signed never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.status IN ('confirmed', 'refused')
       AND NEW.closed_by IN (receipt.posted_by, receipt.created_by) THEN
        RAISE EXCEPTION 'whoever drafted or posted a receipt does not confirm its review'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'quality_reviews_not_receiver';
    END IF;
    IF NEW.status = 'confirmed' AND NOT EXISTS (
            SELECT 1 FROM quality_decisions d
            WHERE d.id = NEW.decision_id AND d.review_id = NEW.id
              AND d.decided_by = NEW.closed_by) THEN
        RAISE EXCEPTION 'a confirmed review names the decision its confirmer made'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER quality_reviews_guard BEFORE INSERT OR UPDATE OR DELETE ON quality_reviews
    FOR EACH ROW EXECUTE FUNCTION guard_quality_review();

-- Quality decisions, as before (increment 7.4), and: whoever drafted the receipt does not
-- decide either (D22); stock on hold is decided up to what was put on hold; at a site with
-- the flag a release or rejection is confirmed from someone else's review.
CREATE OR REPLACE FUNCTION guard_quality_decision() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    receipt  goods_receipts%ROWTYPE;
    line     goods_receipt_lines%ROWTYPE;
    review   quality_reviews%ROWTYPE;
    received bigint;
    decided  bigint;
BEGIN
    SELECT * INTO line FROM goods_receipt_lines
    WHERE goods_receipt_id = NEW.goods_receipt_id AND line_no = NEW.receipt_line_no
    FOR UPDATE;
    SELECT * INTO receipt FROM goods_receipts WHERE id = NEW.goods_receipt_id;
    IF receipt.status IS DISTINCT FROM 'posted' THEN
        RAISE EXCEPTION 'only a posted goods receipt is released or held'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.branch_id IS DISTINCT FROM receipt.branch_id THEN
        RAISE EXCEPTION 'a quality decision is made at the receipt''s site'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.decided_by IN (receipt.posted_by, receipt.created_by) THEN
        RAISE EXCEPTION 'whoever drafted or posted a receipt does not release, hold or reject it'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'quality_decisions_not_receiver';
    END IF;
    IF NOT EXISTS (
            SELECT 1 FROM inventory_postings
            WHERE id = NEW.posting_id AND kind = 'bucket_move'
              AND source_type = 'quality_decision' AND source_id = NEW.id) THEN
        RAISE EXCEPTION 'a quality decision is posted as its own bucket move'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.from_bucket = 'quarantine' THEN
        SELECT quantity INTO received FROM inventory_entries
        WHERE posting_id = receipt.posting_id AND batch_id = line.batch_id
          AND location_id = receipt.location_id AND bucket = 'quarantine';
    ELSE
        SELECT sum(base_quantity) INTO received FROM quality_decisions
        WHERE goods_receipt_id = NEW.goods_receipt_id AND receipt_line_no = NEW.receipt_line_no
          AND from_bucket = 'quarantine' AND bucket = 'on_hold';
    END IF;
    SELECT coalesce(sum(base_quantity), 0) INTO decided FROM quality_decisions
    WHERE goods_receipt_id = NEW.goods_receipt_id AND receipt_line_no = NEW.receipt_line_no
      AND from_bucket = NEW.from_bucket;
    IF decided + NEW.base_quantity > coalesce(received, 0) THEN
        RAISE EXCEPTION 'released and held never exceed what the receipt line put into quarantine or on hold'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.review_id IS NULL AND NEW.outcome IN ('release', 'reject')
       AND site_flag_on(NEW.branch_id, 'receiving_qa') THEN
        RAISE EXCEPTION 'at this site a release or rejection is confirmed by a second person'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'quality_decisions_two_people';
    END IF;
    IF NEW.review_id IS NOT NULL THEN
        SELECT * INTO review FROM quality_reviews WHERE id = NEW.review_id FOR UPDATE;
        IF review.status IS DISTINCT FROM 'pending'
           OR (review.goods_receipt_id, review.receipt_line_no, review.outcome,
               review.from_bucket, review.base_quantity)
              IS DISTINCT FROM
              (NEW.goods_receipt_id, NEW.receipt_line_no, NEW.outcome, NEW.from_bucket,
               NEW.base_quantity) THEN
            RAISE EXCEPTION 'a decision confirms a waiting review as it was signed'
                USING ERRCODE = 'check_violation';
        END IF;
        IF review.reviewed_by = NEW.decided_by THEN
            RAISE EXCEPTION 'the person who signed a review does not confirm it'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'quality_decisions_two_people';
        END IF;
    END IF;
    RETURN NEW;
END $$;

-- Receiving scans (plan 11.1 step 1) join the scan log.
ALTER TABLE scan_events
    DROP CONSTRAINT scan_events_action_check,
    ADD CONSTRAINT scan_events_action_check CHECK (action IN ('identify', 'move', 'receive')),
    ADD COLUMN goods_receipt_id uuid,
    ADD COLUMN handling_unit_id uuid REFERENCES handling_units (id),
    ADD CONSTRAINT scan_events_receipt_fk
        FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id);
