-- Stock counts (stock take; plan `stock-take`, ADR 0018).
--
-- A count is started at one site over a scope: chosen locations (never transit or dispatch
-- staging) and either every SKU or chosen SKUs. Its sheet is the scope's balances at the start;
-- counters (`inventory.count.post`) count blind and may add found stock; each save records the
-- balance at that moment as the expected quantity. Once submitted, a holder of
-- `inventory.count.approve` who neither counted nor submitted it sends lines back for a recount,
-- approves it (the variances post as `count` postings of at most 500 lines, with one entry in
-- the Stock journal at average cost) or cancels it. A location + SKU is in at most one open
-- count, and a frozen scope takes no other posting until the count ends or the freeze is lifted.
-- Counts are numbered per site, SC-<branch code>-000001 (ADR 0006: branch-owned documents).

CREATE TYPE stock_count_status AS ENUM ('counting', 'submitted', 'posted', 'cancelled');

CREATE TABLE stock_count_numbers (
    organization_id uuid    NOT NULL,
    branch_id       uuid    NOT NULL,
    last_number     integer NOT NULL CHECK (last_number > 0),
    PRIMARY KEY (organization_id, branch_id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id)
);

CREATE TABLE stock_counts (
    id                  uuid               PRIMARY KEY,
    organization_id     uuid               NOT NULL REFERENCES organizations (id),
    branch_id           uuid               NOT NULL,
    number              integer            NOT NULL CHECK (number > 0),
    -- SC-MAIN-000001.
    reference           text               NOT NULL CHECK (reference ~ '^SC-[A-Z0-9_-]{1,20}-[0-9]{6,}$'),
    status              stock_count_status NOT NULL DEFAULT 'counting',
    -- Every active countable location of the site at the start (else chosen ones).
    all_locations       boolean            NOT NULL,
    -- Every SKU at the scope's locations (else the SKUs in stock_count_skus).
    all_skus            boolean            NOT NULL,
    -- Chosen at the start: no other posting changes a scoped location + SKU while open.
    frozen              boolean            NOT NULL,
    note                text               CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 1000),
    created_by          uuid               NOT NULL REFERENCES users (id),
    created_at          timestamptz        NOT NULL DEFAULT now(),
    updated_at          timestamptz        NOT NULL DEFAULT now(),
    submitted_by        uuid               REFERENCES users (id),
    submitted_at        timestamptz,
    approved_by         uuid               REFERENCES users (id),
    approved_at         timestamptz,
    -- The Stock journal entry (none when the variances are worth nothing at cost).
    finance_entry_id    uuid,
    cancelled_by        uuid               REFERENCES users (id),
    cancelled_at        timestamptz,
    cancel_reason       text               CHECK (cancel_reason IS NULL OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    freeze_lifted_by    uuid               REFERENCES users (id),
    freeze_lifted_at    timestamptz,
    freeze_lift_reason  text               CHECK (freeze_lift_reason IS NULL OR length(btrim(freeze_lift_reason)) BETWEEN 1 AND 500),
    version             integer            NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, branch_id, id),
    CONSTRAINT stock_counts_number UNIQUE (organization_id, branch_id, number),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, finance_entry_id) REFERENCES finance_entries (organization_id, id),
    CONSTRAINT stock_counts_submitted CHECK (
        status IN ('counting', 'cancelled')
        OR (submitted_by IS NOT NULL AND submitted_at IS NOT NULL)),
    CONSTRAINT stock_counts_approved CHECK (
        (status = 'posted') = (approved_by IS NOT NULL AND approved_at IS NOT NULL)),
    CONSTRAINT stock_counts_entry CHECK (finance_entry_id IS NULL OR status = 'posted'),
    CONSTRAINT stock_counts_cancelled CHECK (
        (status = 'cancelled')
        = (cancelled_by IS NOT NULL AND cancelled_at IS NOT NULL AND cancel_reason IS NOT NULL)),
    CONSTRAINT stock_counts_freeze_lifted CHECK (
        (freeze_lifted_at IS NULL) = (freeze_lifted_by IS NULL)
        AND (freeze_lifted_at IS NULL) = (freeze_lift_reason IS NULL)
        AND (freeze_lifted_at IS NULL OR frozen)),
    -- Four eyes: the submitter never approves (nor anyone who counted: guard below).
    CONSTRAINT stock_counts_four_eyes CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

CREATE INDEX stock_counts_site_idx ON stock_counts (organization_id, branch_id, created_at DESC);
CREATE INDEX stock_counts_open_idx ON stock_counts (organization_id, status)
    WHERE status IN ('counting', 'submitted');

-- What the count covers. Written only in the transaction that starts the count.
CREATE TABLE stock_count_locations (
    count_id        uuid NOT NULL,
    organization_id uuid NOT NULL,
    branch_id       uuid NOT NULL,
    location_id     uuid NOT NULL,
    PRIMARY KEY (count_id, location_id),
    FOREIGN KEY (organization_id, branch_id, count_id)
        REFERENCES stock_counts (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, branch_id, location_id)
        REFERENCES locations (organization_id, branch_id, id)
);

CREATE INDEX stock_count_locations_location_idx ON stock_count_locations (location_id);

CREATE TABLE stock_count_skus (
    count_id        uuid NOT NULL,
    organization_id uuid NOT NULL,
    sku_id          uuid NOT NULL,
    PRIMARY KEY (count_id, sku_id),
    FOREIGN KEY (organization_id, count_id) REFERENCES stock_counts (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id)
);

-- A sheet line (a balance in scope at the start) or found stock added by a counter. The
-- latest count of the line is here; every save is kept in stock_count_line_counts.
CREATE TABLE stock_count_lines (
    id                 uuid         PRIMARY KEY,
    count_id           uuid         NOT NULL,
    organization_id    uuid         NOT NULL,
    branch_id          uuid         NOT NULL,
    line_no            integer      NOT NULL CHECK (line_no > 0),
    location_id        uuid         NOT NULL,
    sku_id             uuid         NOT NULL,
    -- A recorded batch, or (found stock only) a lot not recorded yet, recorded on approval.
    batch_id           uuid,
    lot_number         text         CHECK (lot_number IS NULL OR length(btrim(lot_number)) BETWEEN 1 AND 100),
    expires_on         date,
    expiry_precision   expiry_precision,
    bucket             stock_bucket NOT NULL,
    -- On the sheet from the start (false: found stock added while counting).
    on_sheet           boolean      NOT NULL,
    -- Counting round: 1, then one more for each recount.
    round              integer      NOT NULL DEFAULT 1 CHECK (round > 0),
    -- The latest count of this round: base units, as entered, and the balance then.
    counted_base       bigint       CHECK (counted_base IS NULL OR counted_base >= 0),
    entered_quantity   bigint       CHECK (entered_quantity IS NULL OR entered_quantity >= 0),
    entered_unit       text,
    sku_uom_id         uuid,
    expected_base      bigint       CHECK (expected_base IS NULL OR expected_base >= 0),
    -- The balance's last posting when the count was saved (null: no balance then).
    balance_posting_id uuid,
    counted_by         uuid         REFERENCES users (id),
    counted_at         timestamptz,
    -- Set on approval: why it differs, and what was posted (counted − expected).
    reason             text         CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 500),
    posted_quantity    bigint,
    version            integer      NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    CONSTRAINT stock_count_lines_line_no UNIQUE (count_id, line_no),
    FOREIGN KEY (organization_id, branch_id, count_id)
        REFERENCES stock_counts (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, branch_id, location_id)
        REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, sku_id, batch_id) REFERENCES batches (organization_id, sku_id, id),
    FOREIGN KEY (organization_id, sku_id, sku_uom_id) REFERENCES sku_uoms (organization_id, sku_id, id),
    CONSTRAINT stock_count_lines_batch CHECK (
        (batch_id IS NOT NULL AND lot_number IS NULL AND expires_on IS NULL
         AND expiry_precision IS NULL)
        OR (lot_number IS NOT NULL AND expires_on IS NOT NULL AND expiry_precision IS NOT NULL
            AND NOT on_sheet)
        OR (batch_id IS NOT NULL AND lot_number IS NOT NULL AND expires_on IS NOT NULL
            AND expiry_precision IS NOT NULL AND NOT on_sheet)),
    CONSTRAINT stock_count_lines_counted CHECK (
        (counted_base IS NULL) = (entered_quantity IS NULL)
        AND (counted_base IS NULL) = (entered_unit IS NULL)
        AND (counted_base IS NULL) = (expected_base IS NULL)
        AND (counted_base IS NULL) = (counted_by IS NULL)
        AND (counted_base IS NULL) = (counted_at IS NULL)
        AND (counted_base IS NOT NULL OR balance_posting_id IS NULL)),
    CONSTRAINT stock_count_lines_posted CHECK (
        posted_quantity IS NULL OR (counted_base IS NOT NULL
                                    AND posted_quantity = counted_base - expected_base))
);

-- One line per balance: location, SKU, batch (or the lot to record) and bucket.
CREATE UNIQUE INDEX stock_count_lines_one_per_balance ON stock_count_lines
    (count_id, location_id, sku_id,
     COALESCE(batch_id::text, 'lot:' || batch_lot_key(lot_number)), bucket);
CREATE INDEX stock_count_lines_count_idx ON stock_count_lines (count_id, line_no);

-- Every count saved, round by round: the history a recount keeps.
CREATE TABLE stock_count_line_counts (
    line_id            uuid        NOT NULL REFERENCES stock_count_lines (id),
    count_id           uuid        NOT NULL,
    organization_id    uuid        NOT NULL,
    round              integer     NOT NULL CHECK (round > 0),
    counted_base       bigint      NOT NULL CHECK (counted_base >= 0),
    entered_quantity   bigint      NOT NULL CHECK (entered_quantity >= 0),
    entered_unit       text        NOT NULL,
    expected_base      bigint      NOT NULL CHECK (expected_base >= 0),
    balance_posting_id uuid,
    counted_by         uuid        NOT NULL REFERENCES users (id),
    counted_at         timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, count_id) REFERENCES stock_counts (organization_id, id)
);

CREATE INDEX stock_count_line_counts_line_idx ON stock_count_line_counts (line_id, counted_at);
CREATE INDEX stock_count_line_counts_counter_idx ON stock_count_line_counts (count_id, counted_by);

-- The ledger postings an approval made (at most 500 lines each).
CREATE TABLE stock_count_postings (
    count_id        uuid     NOT NULL,
    organization_id uuid     NOT NULL,
    branch_id       uuid     NOT NULL,
    chunk_no        smallint NOT NULL CHECK (chunk_no > 0),
    posting_id      uuid     NOT NULL UNIQUE,
    PRIMARY KEY (count_id, chunk_no),
    FOREIGN KEY (organization_id, branch_id, count_id)
        REFERENCES stock_counts (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, branch_id, posting_id)
        REFERENCES inventory_postings (organization_id, branch_id, id)
);

-- ---------------------------------------------------------------------------
-- Guards
-- ---------------------------------------------------------------------------

-- Site, number, scope and starter never change; the status only along the lifecycle; the
-- approver neither submitted nor counted; a posted or cancelled count never changes.
CREATE FUNCTION guard_stock_count() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status IN ('posted', 'cancelled') THEN
        RAISE EXCEPTION 'a posted or cancelled count never changes'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_counts_fixed';
    END IF;
    IF (NEW.id, NEW.organization_id, NEW.branch_id, NEW.number, NEW.reference,
        NEW.all_locations, NEW.all_skus, NEW.frozen, NEW.note, NEW.created_by, NEW.created_at)
       IS DISTINCT FROM
       (OLD.id, OLD.organization_id, OLD.branch_id, OLD.number, OLD.reference,
        OLD.all_locations, OLD.all_skus, OLD.frozen, OLD.note, OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'a count''s site, number, scope and starter never change'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_counts_fixed';
    END IF;
    IF OLD.freeze_lifted_at IS NOT NULL
       AND (NEW.freeze_lifted_at, NEW.freeze_lifted_by, NEW.freeze_lift_reason)
           IS DISTINCT FROM (OLD.freeze_lifted_at, OLD.freeze_lifted_by, OLD.freeze_lift_reason) THEN
        RAISE EXCEPTION 'a lifted freeze stays lifted'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_counts_fixed';
    END IF;
    IF NEW.status <> OLD.status AND (OLD.status, NEW.status) NOT IN (
        ('counting', 'submitted'), ('submitted', 'counting'), ('submitted', 'posted'),
        ('counting', 'cancelled'), ('submitted', 'cancelled')) THEN
        RAISE EXCEPTION 'a count does not go from % to %', OLD.status, NEW.status
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_counts_fixed';
    END IF;
    IF NEW.status = 'posted' AND EXISTS (
            SELECT 1 FROM stock_count_line_counts
            WHERE count_id = NEW.id AND counted_by = NEW.approved_by) THEN
        RAISE EXCEPTION 'whoever counted a line does not approve the count'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_counts_four_eyes';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER stock_counts_guard BEFORE UPDATE ON stock_counts
    FOR EACH ROW EXECUTE FUNCTION guard_stock_count();
CREATE TRIGGER stock_counts_no_delete BEFORE DELETE ON stock_counts
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER stock_counts_no_truncate BEFORE TRUNCATE ON stock_counts
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- The scope is written with the count (same transaction), never after; transit and dispatch
-- staging are never counted.
CREATE FUNCTION guard_stock_count_scope() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    started timestamptz;
    kind location_type;
BEGIN
    IF TG_OP <> 'INSERT' THEN
        RAISE EXCEPTION 'a count''s scope never changes'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_count_scope_fixed';
    END IF;
    SELECT created_at INTO started FROM stock_counts WHERE id = NEW.count_id;
    IF started IS DISTINCT FROM now() THEN
        RAISE EXCEPTION 'a count''s scope is set when it starts'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_count_scope_fixed';
    END IF;
    IF TG_TABLE_NAME = 'stock_count_locations' THEN
        SELECT location_type INTO kind FROM locations WHERE id = NEW.location_id;
        IF kind IN ('transit', 'dispatch') THEN
            RAISE EXCEPTION 'transit and dispatch staging are never counted'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_count_locations_countable';
        END IF;
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER stock_count_locations_guard BEFORE INSERT OR UPDATE OR DELETE ON stock_count_locations
    FOR EACH ROW EXECUTE FUNCTION guard_stock_count_scope();
CREATE TRIGGER stock_count_locations_no_truncate BEFORE TRUNCATE ON stock_count_locations
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER stock_count_skus_guard BEFORE INSERT OR UPDATE OR DELETE ON stock_count_skus
    FOR EACH ROW EXECUTE FUNCTION guard_stock_count_scope();
CREATE TRIGGER stock_count_skus_no_truncate BEFORE TRUNCATE ON stock_count_skus
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- At commit: a count names at least one location (and a SKU unless it covers all), and no
-- location + SKU of it is in another open count. Counts of one site are checked one at a time.
CREATE FUNCTION check_stock_count_scope() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(hashtextextended(
        'stock_count_site:' || NEW.organization_id || ':' || NEW.branch_id, 0));
    IF NOT EXISTS (SELECT 1 FROM stock_count_locations WHERE count_id = NEW.id) THEN
        RAISE EXCEPTION 'a count names at least one location'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_counts_scope';
    END IF;
    IF NOT NEW.all_skus AND NOT EXISTS (SELECT 1 FROM stock_count_skus WHERE count_id = NEW.id) THEN
        RAISE EXCEPTION 'a count of chosen SKUs names at least one'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_counts_scope';
    END IF;
    IF EXISTS (
            SELECT 1
            FROM stock_counts o
            JOIN stock_count_locations ol ON ol.count_id = o.id
            JOIN stock_count_locations nl ON nl.count_id = NEW.id AND nl.location_id = ol.location_id
            WHERE o.organization_id = NEW.organization_id AND o.branch_id = NEW.branch_id
              AND o.id <> NEW.id AND o.status IN ('counting', 'submitted')
              AND (o.all_skus OR NEW.all_skus OR EXISTS (
                       SELECT 1 FROM stock_count_skus os
                       JOIN stock_count_skus ns ON ns.count_id = NEW.id AND ns.sku_id = os.sku_id
                       WHERE os.count_id = o.id))) THEN
        RAISE EXCEPTION 'a location and SKU is in at most one open count'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_counts_one_open';
    END IF;
    RETURN NULL;
END $$;

CREATE CONSTRAINT TRIGGER stock_counts_scope AFTER INSERT ON stock_counts
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION check_stock_count_scope();

-- Lines are added only while counting; a line's balance never changes; counts are saved
-- only while counting; the reason, posted quantity and a found lot's batch are set only by
-- the approval (while submitted). Lines are never deleted.
CREATE FUNCTION guard_stock_count_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent stock_count_status;
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'a count line is never deleted'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_count_lines_fixed';
    END IF;
    SELECT status INTO parent FROM stock_counts WHERE id = NEW.count_id;
    IF TG_OP = 'INSERT' THEN
        IF parent <> 'counting' OR NEW.reason IS NOT NULL OR NEW.posted_quantity IS NOT NULL THEN
            RAISE EXCEPTION 'lines are added only while counting'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_count_lines_fixed';
        END IF;
        RETURN NEW;
    END IF;
    IF (NEW.id, NEW.count_id, NEW.organization_id, NEW.branch_id, NEW.line_no, NEW.location_id,
        NEW.sku_id, NEW.lot_number, NEW.expires_on, NEW.expiry_precision, NEW.bucket, NEW.on_sheet)
       IS DISTINCT FROM
       (OLD.id, OLD.count_id, OLD.organization_id, OLD.branch_id, OLD.line_no, OLD.location_id,
        OLD.sku_id, OLD.lot_number, OLD.expires_on, OLD.expiry_precision, OLD.bucket, OLD.on_sheet)
       OR (OLD.batch_id IS NOT NULL AND NEW.batch_id IS DISTINCT FROM OLD.batch_id) THEN
        RAISE EXCEPTION 'a count line''s balance never changes'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_count_lines_fixed';
    END IF;
    IF parent = 'counting' THEN
        IF NEW.reason IS DISTINCT FROM OLD.reason
           OR NEW.posted_quantity IS DISTINCT FROM OLD.posted_quantity
           OR NEW.batch_id IS DISTINCT FROM OLD.batch_id
           OR NEW.round < OLD.round THEN
            RAISE EXCEPTION 'only counts are saved while counting'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_count_lines_fixed';
        END IF;
    ELSIF parent = 'submitted' THEN
        IF (NEW.round, NEW.counted_base, NEW.entered_quantity, NEW.entered_unit, NEW.sku_uom_id,
            NEW.expected_base, NEW.balance_posting_id, NEW.counted_by, NEW.counted_at)
           IS DISTINCT FROM
           (OLD.round, OLD.counted_base, OLD.entered_quantity, OLD.entered_unit, OLD.sku_uom_id,
            OLD.expected_base, OLD.balance_posting_id, OLD.counted_by, OLD.counted_at) THEN
            RAISE EXCEPTION 'a submitted count''s counts are fixed'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_count_lines_fixed';
        END IF;
    ELSE
        RAISE EXCEPTION 'a posted or cancelled count''s lines never change'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_count_lines_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER stock_count_lines_guard BEFORE INSERT OR UPDATE OR DELETE ON stock_count_lines
    FOR EACH ROW EXECUTE FUNCTION guard_stock_count_line();
CREATE TRIGGER stock_count_lines_no_truncate BEFORE TRUNCATE ON stock_count_lines
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

CREATE TRIGGER stock_count_line_counts_append_only
    BEFORE UPDATE OR DELETE ON stock_count_line_counts
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER stock_count_line_counts_no_truncate BEFORE TRUNCATE ON stock_count_line_counts
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER stock_count_postings_append_only
    BEFORE UPDATE OR DELETE ON stock_count_postings
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER stock_count_postings_no_truncate BEFORE TRUNCATE ON stock_count_postings
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- ---------------------------------------------------------------------------
-- Freeze: while a frozen count is open, only its own `count` postings change its scope.
-- ---------------------------------------------------------------------------

-- The open, frozen count holding a location + SKU, if any.
CREATE FUNCTION stock_count_frozen(org uuid, loc uuid, sku uuid) RETURNS text
    LANGUAGE sql STABLE
    RETURN (SELECT c.reference
            FROM stock_count_locations cl
            JOIN stock_counts c ON c.id = cl.count_id
            WHERE cl.location_id = loc AND c.organization_id = org
              AND c.status IN ('counting', 'submitted')
              AND c.frozen AND c.freeze_lifted_at IS NULL
              AND (c.all_skus OR EXISTS (SELECT 1 FROM stock_count_skus s
                                         WHERE s.count_id = c.id AND s.sku_id = sku))
            LIMIT 1);

CREATE FUNCTION guard_frozen_stock() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    held text;
BEGIN
    held := stock_count_frozen(NEW.organization_id, NEW.location_id, NEW.sku_id);
    IF held IS NOT NULL
       AND (SELECT kind FROM inventory_postings WHERE id = NEW.posting_id) <> 'count' THEN
        RAISE EXCEPTION 'stock frozen by count %', held
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_frozen';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER inventory_entries_frozen BEFORE INSERT ON inventory_entries
    FOR EACH ROW EXECUTE FUNCTION guard_frozen_stock();

-- ---------------------------------------------------------------------------
-- Ledger rules: a `count` posting needs a reason, never touches transit or dispatch staging,
-- and is never reversed (a wrong count is corrected by a new count).
-- ---------------------------------------------------------------------------

ALTER TABLE inventory_postings ADD CONSTRAINT inventory_postings_count_reason
    CHECK (kind <> 'count' OR reason IS NOT NULL);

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
    ELSIF NEW.kind IN ('receipt', 'issue', 'bucket_move', 'count') AND EXISTS (
            SELECT 1 FROM inventory_entries e JOIN locations l ON l.id = e.location_id
            WHERE e.posting_id = NEW.id AND l.location_type = 'transit') THEN
        broken := 'stock in transit moves only by transfers and adjustments';
    ELSIF NEW.kind IN ('receipt', 'issue', 'bucket_move', 'transfer_dispatch', 'transit_release',
                       'transfer_receipt', 'count') AND EXISTS (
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

-- ---------------------------------------------------------------------------
-- Finance (gate 2 A; BD-53 exception for counts): the Stock journal and its two accounts,
-- seeded as a proposal the accountant may change through the account mapping (A3).
-- ---------------------------------------------------------------------------

CREATE FUNCTION seed_finance_stock_counts(org uuid) RETURNS void LANGUAGE sql AS $$
    INSERT INTO finance_accounts (id, organization_id, code, name, kind) VALUES
        (gen_random_uuid(), org, '1200', 'Inventory', 'other'),
        (gen_random_uuid(), org, '5150', 'Stock count differences', 'expense')
    ON CONFLICT (organization_id, code) DO NOTHING;
    INSERT INTO finance_journals (id, organization_id, code, name, kind)
    VALUES (gen_random_uuid(), org, 'STK', 'Stock', 'adjustment')
    ON CONFLICT (organization_id, code) DO NOTHING;
$$;

CREATE OR REPLACE FUNCTION seed_finance_for_new_organization() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM seed_finance_defaults(NEW.id);
    PERFORM seed_finance_sales_credits(NEW.id);
    PERFORM seed_finance_write_offs(NEW.id);
    PERFORM seed_finance_stock_counts(NEW.id);
    RETURN NEW;
END;
$$;

SELECT seed_finance_stock_counts(id) FROM organizations;
