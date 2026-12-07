-- Main → branch stock transfers with transfer pricing (ADR 0014; plan `branch-pricing`
-- phase 3, decisions Q1 and Q2).
--
-- A transfer is drafted for a receiving branch, submitted, approved by a head of the
-- supplying site who neither drafted nor submitted it, dispatched by the supplier and received
-- by the branch. Dispatch posts at the sender: each batch moves into the sender's transit
-- location, and each line's transfer price is fixed (organization average × (1 + transfer
-- markup)). Receipt posts twice in one transaction, one site each: out of the sender's transit,
-- into the receiver's stock (available, or the damaged bucket). A short quantity stays in
-- transit until it is resolved as found (received then) or lost (written off with a reason).
-- The receiver's own moving average cost of the SKU moves by the transfer value received;
-- company stock value keeps the organization average (BD-07, BD-20).

CREATE TYPE transfer_status AS ENUM
    ('draft', 'submitted', 'approved', 'rejected', 'cancelled', 'dispatched', 'received');
CREATE TYPE transfer_resolution_kind AS ENUM ('found', 'lost');

CREATE TABLE transfer_numbers (
    organization_id uuid    PRIMARY KEY REFERENCES organizations (id),
    last_number     integer NOT NULL CHECK (last_number > 0)
);

CREATE TABLE transfers (
    id                    uuid            PRIMARY KEY,
    organization_id       uuid            NOT NULL REFERENCES organizations (id),
    number                integer         NOT NULL CHECK (number > 0),
    from_branch_id        uuid            NOT NULL,
    to_branch_id          uuid            NOT NULL,
    status                transfer_status NOT NULL DEFAULT 'draft',
    -- Why the branch needs it (optional).
    note                  text            CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 1000),
    created_by            uuid            NOT NULL REFERENCES users (id),
    created_at            timestamptz     NOT NULL DEFAULT now(),
    updated_by            uuid            NOT NULL REFERENCES users (id),
    updated_at            timestamptz     NOT NULL DEFAULT now(),
    submitted_by          uuid            REFERENCES users (id),
    submitted_at          timestamptz,
    -- The approval or rejection, by a head of the supplying site.
    decided_by            uuid            REFERENCES users (id),
    decided_at            timestamptz,
    decision_comment      text            CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    cancelled_by          uuid            REFERENCES users (id),
    cancelled_at          timestamptz,
    cancel_reason         text            CHECK (cancel_reason IS NULL OR length(btrim(cancel_reason)) BETWEEN 1 AND 1000),
    -- Dispatch: the sender's posting and the pricing setting version the prices came from.
    dispatched_by         uuid            REFERENCES users (id),
    dispatched_at         timestamptz,
    dispatch_posting_id   uuid,
    settings_proposal_id  uuid,
    -- Receipt: where it was put, and the two postings (sender's transit out, receiver in).
    received_by           uuid            REFERENCES users (id),
    received_at           timestamptz,
    receiving_location_id uuid,
    release_posting_id    uuid,
    receipt_posting_id    uuid,
    version               integer         NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, from_branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, to_branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, from_branch_id, dispatch_posting_id)
        REFERENCES inventory_postings (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, from_branch_id, release_posting_id)
        REFERENCES inventory_postings (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, to_branch_id, receipt_posting_id)
        REFERENCES inventory_postings (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, to_branch_id, receiving_location_id)
        REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, settings_proposal_id) REFERENCES setting_proposals (organization_id, id),
    CONSTRAINT transfers_two_sites CHECK (from_branch_id <> to_branch_id),
    CONSTRAINT transfers_submitted CHECK (
        status IN ('draft', 'cancelled')
        OR (submitted_by IS NOT NULL AND submitted_at IS NOT NULL)),
    CONSTRAINT transfers_decided CHECK (
        (status IN ('draft', 'submitted') AND decided_by IS NULL)
        OR (status IN ('approved', 'rejected', 'dispatched', 'received')
            AND decided_by IS NOT NULL AND decided_at IS NOT NULL)
        OR status = 'cancelled'),
    CONSTRAINT transfers_rejection_comment CHECK (status <> 'rejected' OR decision_comment IS NOT NULL),
    -- Four eyes, held here too: the drafter and the submitter never decide it.
    CONSTRAINT transfers_four_eyes CHECK (
        decided_by IS NULL OR (decided_by <> created_by AND decided_by <> submitted_by)),
    CONSTRAINT transfers_cancelled CHECK (
        (status = 'cancelled')
        = (cancelled_by IS NOT NULL AND cancelled_at IS NOT NULL AND cancel_reason IS NOT NULL)),
    CONSTRAINT transfers_dispatched CHECK (
        (status IN ('dispatched', 'received'))
        = (dispatched_by IS NOT NULL AND dispatched_at IS NOT NULL
           AND dispatch_posting_id IS NOT NULL AND settings_proposal_id IS NOT NULL)),
    CONSTRAINT transfers_received CHECK (
        (status = 'received')
        = (received_by IS NOT NULL AND received_at IS NOT NULL AND receiving_location_id IS NOT NULL
           AND release_posting_id IS NOT NULL AND receipt_posting_id IS NOT NULL))
);

CREATE INDEX transfers_status_idx ON transfers (organization_id, status, number DESC);
CREATE INDEX transfers_to_idx ON transfers (organization_id, to_branch_id, number DESC);
CREATE INDEX transfers_from_idx ON transfers (organization_id, from_branch_id, number DESC);

-- Number, sites and drafter never change; the note only as a draft; the status only along
-- the lifecycle; a rejected or cancelled transfer never changes.
CREATE FUNCTION guard_transfer() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status IN ('rejected', 'cancelled') THEN
        RAISE EXCEPTION 'a rejected or cancelled transfer never changes'
            USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.number, NEW.from_branch_id, NEW.to_branch_id,
        NEW.created_by, NEW.created_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.number, OLD.from_branch_id, OLD.to_branch_id,
        OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'a transfer''s number, sites and drafter never change'
            USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status <> 'draft' AND NEW.note IS DISTINCT FROM OLD.note THEN
        RAISE EXCEPTION 'a submitted transfer''s note is frozen' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.status <> OLD.status AND (OLD.status, NEW.status) NOT IN (
        ('draft', 'submitted'), ('draft', 'cancelled'),
        ('submitted', 'approved'), ('submitted', 'rejected'), ('submitted', 'cancelled'),
        ('approved', 'dispatched'), ('approved', 'cancelled'),
        ('dispatched', 'received')) THEN
        RAISE EXCEPTION 'a transfer does not go from % to %', OLD.status, NEW.status
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER transfers_guard BEFORE UPDATE ON transfers
    FOR EACH ROW EXECUTE FUNCTION guard_transfer();
CREATE TRIGGER transfers_no_delete BEFORE DELETE ON transfers
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER transfers_no_truncate BEFORE TRUNCATE ON transfers
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- What is asked for: a SKU in one of its sale units.
CREATE TABLE transfer_lines (
    transfer_id        uuid          NOT NULL,
    organization_id    uuid          NOT NULL,
    line_no            integer       NOT NULL CHECK (line_no BETWEEN 1 AND 200),
    sku_id             uuid          NOT NULL,
    unit_code          text          NOT NULL,
    -- The approved unit version (null: the SKU's base unit) and its base units.
    sku_uom_id         uuid,
    base_quantity      bigint        NOT NULL CHECK (base_quantity > 0),
    -- Requested, in the unit.
    quantity           bigint        NOT NULL CHECK (quantity BETWEEN 1 AND 1000000),
    -- Fixed at dispatch: the organization average per base unit, the transfer cost per base
    -- unit (average × (1 + markup), 6 places) and the transfer price per unit (cents).
    average_cost       numeric(20,6) CHECK (average_cost IS NULL OR average_cost > 0),
    transfer_unit_cost numeric(20,6) CHECK (transfer_unit_cost IS NULL OR transfer_unit_cost > 0),
    transfer_price     numeric(14,2) CHECK (transfer_price IS NULL OR transfer_price > 0),
    PRIMARY KEY (transfer_id, line_no),
    CONSTRAINT transfer_lines_one_per_unit UNIQUE (transfer_id, sku_id, unit_code),
    FOREIGN KEY (organization_id, transfer_id) REFERENCES transfers (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, sku_id, sku_uom_id) REFERENCES sku_uoms (organization_id, sku_id, id),
    CONSTRAINT transfer_lines_priced_together CHECK (
        (average_cost IS NULL) = (transfer_unit_cost IS NULL)
        AND (average_cost IS NULL) = (transfer_price IS NULL))
);

CREATE INDEX transfer_lines_sku_idx ON transfer_lines (organization_id, sku_id);

-- Lines are written while their transfer is a draft; while it is approved only the prices
-- are set (by the dispatch, just before the status moves).
CREATE FUNCTION guard_transfer_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent transfer_status;
BEGIN
    SELECT status INTO parent FROM transfers
    WHERE id = COALESCE(NEW.transfer_id, OLD.transfer_id);
    IF parent = 'draft' THEN
        RETURN COALESCE(NEW, OLD);
    END IF;
    IF parent = 'approved' AND TG_OP = 'UPDATE'
       AND OLD.average_cost IS NULL
       AND (NEW.transfer_id, NEW.organization_id, NEW.line_no, NEW.sku_id, NEW.unit_code,
            NEW.sku_uom_id, NEW.base_quantity, NEW.quantity)
           IS NOT DISTINCT FROM
           (OLD.transfer_id, OLD.organization_id, OLD.line_no, OLD.sku_id, OLD.unit_code,
            OLD.sku_uom_id, OLD.base_quantity, OLD.quantity) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'the lines of a transfer are frozen once it is submitted'
        USING ERRCODE = 'check_violation';
END $$;

CREATE TRIGGER transfer_lines_guard BEFORE INSERT OR UPDATE OR DELETE ON transfer_lines
    FOR EACH ROW EXECUTE FUNCTION guard_transfer_line();
CREATE TRIGGER transfer_lines_no_truncate BEFORE TRUNCATE ON transfer_lines
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- What was dispatched of a line, batch by batch, and what became of it.
CREATE TABLE transfer_picks (
    transfer_id      uuid     NOT NULL,
    organization_id  uuid     NOT NULL,
    line_no          integer  NOT NULL,
    pick_no          smallint NOT NULL CHECK (pick_no BETWEEN 1 AND 20),
    sku_id           uuid     NOT NULL,
    batch_id         uuid     NOT NULL,
    -- The sender's location it was taken from.
    from_location_id uuid     NOT NULL,
    -- In the line's unit.
    quantity         bigint   NOT NULL CHECK (quantity > 0),
    -- Set once, at receipt; the rest is short, in transit.
    received_quantity bigint  CHECK (received_quantity IS NULL OR received_quantity >= 0),
    damaged_quantity  bigint  CHECK (damaged_quantity IS NULL OR damaged_quantity >= 0),
    -- Resolutions of the short quantity so far.
    found_quantity   bigint   NOT NULL DEFAULT 0 CHECK (found_quantity >= 0),
    lost_quantity    bigint   NOT NULL DEFAULT 0 CHECK (lost_quantity >= 0),
    PRIMARY KEY (transfer_id, line_no, pick_no),
    CONSTRAINT transfer_picks_one_per_batch UNIQUE (transfer_id, line_no, batch_id, from_location_id),
    FOREIGN KEY (transfer_id, line_no) REFERENCES transfer_lines (transfer_id, line_no),
    FOREIGN KEY (organization_id, sku_id, batch_id) REFERENCES batches (organization_id, sku_id, id),
    FOREIGN KEY (organization_id, from_location_id) REFERENCES locations (organization_id, id),
    CONSTRAINT transfer_picks_received_together CHECK (
        (received_quantity IS NULL) = (damaged_quantity IS NULL)),
    CONSTRAINT transfer_picks_resolved_after_receipt CHECK (
        received_quantity IS NOT NULL OR (found_quantity = 0 AND lost_quantity = 0)),
    CONSTRAINT transfer_picks_accounted CHECK (
        coalesce(received_quantity, 0) + coalesce(damaged_quantity, 0)
        + found_quantity + lost_quantity <= quantity)
);

-- Picks are added by the dispatch (transfer still approved); the receipt sets what arrived,
-- once (dispatched); resolutions only add found or lost (received). Never deleted.
CREATE FUNCTION guard_transfer_pick() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent transfer_status;
BEGIN
    SELECT status INTO parent FROM transfers WHERE id = NEW.transfer_id;
    IF TG_OP = 'INSERT' THEN
        IF parent = 'approved' AND NEW.received_quantity IS NULL
           AND NEW.found_quantity = 0 AND NEW.lost_quantity = 0 THEN
            RETURN NEW;
        END IF;
    ELSIF (NEW.transfer_id, NEW.organization_id, NEW.line_no, NEW.pick_no, NEW.sku_id,
           NEW.batch_id, NEW.from_location_id, NEW.quantity)
          IS DISTINCT FROM
          (OLD.transfer_id, OLD.organization_id, OLD.line_no, OLD.pick_no, OLD.sku_id,
           OLD.batch_id, OLD.from_location_id, OLD.quantity) THEN
        NULL;
    ELSIF parent = 'dispatched' AND OLD.received_quantity IS NULL
          AND NEW.found_quantity = 0 AND NEW.lost_quantity = 0 THEN
        RETURN NEW;
    ELSIF parent = 'received'
          AND (NEW.received_quantity, NEW.damaged_quantity)
              IS NOT DISTINCT FROM (OLD.received_quantity, OLD.damaged_quantity)
          AND NEW.found_quantity >= OLD.found_quantity
          AND NEW.lost_quantity >= OLD.lost_quantity THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a transfer''s dispatched batches change only by receipt and resolution'
        USING ERRCODE = 'check_violation';
END $$;

CREATE TRIGGER transfer_picks_guard BEFORE INSERT OR UPDATE ON transfer_picks
    FOR EACH ROW EXECUTE FUNCTION guard_transfer_pick();
CREATE TRIGGER transfer_picks_no_delete BEFORE DELETE ON transfer_picks
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER transfer_picks_no_truncate BEFORE TRUNCATE ON transfer_picks
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- Each settlement of a short quantity: found (received then: the sender's transit release and
-- the receiver's receipt) or lost (the sender's adjustment out of transit).
CREATE TABLE transfer_resolutions (
    id                 uuid                     PRIMARY KEY,
    organization_id    uuid                     NOT NULL,
    transfer_id        uuid                     NOT NULL,
    line_no            integer                  NOT NULL,
    pick_no            smallint                 NOT NULL,
    kind               transfer_resolution_kind NOT NULL,
    quantity           bigint                   NOT NULL CHECK (quantity > 0),
    reason             text                     NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    -- The sender's posting: the transit release (found) or the adjustment (lost).
    sender_posting_id  uuid                     NOT NULL,
    -- The receiver's receipt (found only).
    receipt_posting_id uuid,
    resolved_by        uuid                     NOT NULL REFERENCES users (id),
    resolved_at        timestamptz              NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, transfer_id) REFERENCES transfers (organization_id, id),
    FOREIGN KEY (transfer_id, line_no, pick_no) REFERENCES transfer_picks (transfer_id, line_no, pick_no),
    FOREIGN KEY (organization_id, sender_posting_id) REFERENCES inventory_postings (organization_id, id),
    FOREIGN KEY (organization_id, receipt_posting_id) REFERENCES inventory_postings (organization_id, id),
    CONSTRAINT transfer_resolutions_receipt CHECK ((kind = 'found') = (receipt_posting_id IS NOT NULL))
);

CREATE INDEX transfer_resolutions_transfer_idx ON transfer_resolutions (transfer_id, resolved_at);

CREATE TRIGGER transfer_resolutions_append_only BEFORE UPDATE OR DELETE ON transfer_resolutions
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER transfer_resolutions_no_truncate BEFORE TRUNCATE ON transfer_resolutions
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- ---------------------------------------------------------------------------
-- A branch's own cost (decision Q2): the moving average of the transfer prices it received,
-- per base unit. Before the first transfer of a SKU the branch's cost is the organization
-- average × (1 + transfer markup), read, not stored. Moved only by transfer receipts, under
-- a row lock, with a history row each time.
-- ---------------------------------------------------------------------------

CREATE TABLE branch_sku_costs (
    organization_id  uuid          NOT NULL,
    branch_id        uuid          NOT NULL,
    sku_id           uuid          NOT NULL,
    average_cost     numeric(20,6) NOT NULL CHECK (average_cost >= 0),
    -- The latest transfer received: its transfer cost per base unit.
    last_unit_cost   numeric(20,6) NOT NULL CHECK (last_unit_cost >= 0),
    last_transfer_id uuid          NOT NULL,
    version          integer       NOT NULL DEFAULT 1 CHECK (version > 0),
    updated_at       timestamptz   NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, branch_id, sku_id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, last_transfer_id) REFERENCES transfers (organization_id, id)
);

CREATE TRIGGER branch_sku_costs_no_delete BEFORE DELETE ON branch_sku_costs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TABLE branch_sku_cost_changes (
    id              uuid          PRIMARY KEY,
    organization_id uuid          NOT NULL,
    branch_id       uuid          NOT NULL,
    sku_id          uuid          NOT NULL,
    transfer_id     uuid          NOT NULL,
    -- The receiver's receipt posting that brought the stock.
    posting_id      uuid          NOT NULL,
    -- The branch's stock of the SKU (every bucket, outside transit) just before.
    on_hand_before  bigint        NOT NULL,
    quantity        bigint        NOT NULL CHECK (quantity > 0),
    unit_cost       numeric(20,6) NOT NULL CHECK (unit_cost >= 0),
    -- The branch's own average before, or the default it started from.
    average_before  numeric(20,6),
    average_after   numeric(20,6) NOT NULL CHECK (average_after >= 0),
    changed_by      uuid          NOT NULL REFERENCES users (id),
    changed_at      timestamptz   NOT NULL DEFAULT now(),
    UNIQUE (posting_id, sku_id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, transfer_id) REFERENCES transfers (organization_id, id),
    FOREIGN KEY (organization_id, branch_id, posting_id)
        REFERENCES inventory_postings (organization_id, branch_id, id)
);

CREATE INDEX branch_sku_cost_changes_idx
    ON branch_sku_cost_changes (organization_id, branch_id, sku_id, changed_at DESC);

CREATE TRIGGER branch_sku_cost_changes_append_only BEFORE UPDATE OR DELETE ON branch_sku_cost_changes
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER branch_sku_cost_changes_no_truncate BEFORE TRUNCATE ON branch_sku_cost_changes
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- ---------------------------------------------------------------------------
-- One transit location per site, made on first dispatch.
-- ---------------------------------------------------------------------------

CREATE UNIQUE INDEX locations_one_transit_per_site
    ON locations (organization_id, branch_id) WHERE location_type = 'transit';

-- ---------------------------------------------------------------------------
-- Ledger rules (ADR 0012 §3) with the transfer kinds. Transit stock moves only by transfer
-- postings, and by adjustments (a short quantity written off as lost).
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
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id AND kind = 'reversal') THEN
        broken := 'a reversal is not reversed';
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id
            AND kind IN ('transfer_dispatch', 'transit_release', 'transfer_receipt')) THEN
        broken := 'a transfer posting is settled through its transfer, not reversed';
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
