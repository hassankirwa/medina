-- Sales slice 2, step 1.1 (ADR 0015): stock reservations. A reservation is a claim on
-- available stock of one batch at one location for one document line, not a movement: the
-- ledger stays movements only (ADR 0012). Active reservations never exceed the available
-- balance they claim, and no posting may take available stock that is claimed.

CREATE TYPE reservation_status AS ENUM ('active', 'consumed', 'released', 'expired');

CREATE TABLE stock_reservations (
    id                uuid               PRIMARY KEY,
    organization_id   uuid               NOT NULL REFERENCES organizations (id),
    -- The selling site; the location is one of its store locations (never transit).
    branch_id         uuid               NOT NULL,
    location_id       uuid               NOT NULL,
    sku_id            uuid               NOT NULL,
    batch_id          uuid               NOT NULL,
    -- Base units claimed; consumed grows as the issue takes them (picking, slice 3).
    base_quantity     bigint             NOT NULL CHECK (base_quantity > 0),
    consumed_quantity bigint             NOT NULL DEFAULT 0,
    -- The document line the claim is for: a sales order line now.
    source_kind       text               NOT NULL CHECK (source_kind ~ '^[a-z][a-z0-9_]{0,49}$'),
    source_id         uuid               NOT NULL,
    source_line       integer            NOT NULL CHECK (source_line BETWEEN 1 AND 10000),
    status            reservation_status NOT NULL DEFAULT 'active',
    -- When the hold ends (an order awaiting approval, BD-08); null holds until released.
    expires_at        timestamptz,
    created_by        uuid               NOT NULL REFERENCES users (id),
    created_at        timestamptz        NOT NULL DEFAULT now(),
    -- Who closed it (null when the expiry job did), when and why.
    released_by       uuid               REFERENCES users (id),
    released_at       timestamptz,
    release_reason    text               CHECK (release_reason IS NULL
                                                OR length(btrim(release_reason)) BETWEEN 1 AND 500),
    version           integer            NOT NULL DEFAULT 1 CHECK (version > 0),
    FOREIGN KEY (organization_id, branch_id, location_id)
        REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, sku_id, batch_id) REFERENCES batches (organization_id, sku_id, id),
    CONSTRAINT stock_reservations_consumed_within
        CHECK (consumed_quantity BETWEEN 0 AND base_quantity),
    CONSTRAINT stock_reservations_closed_when
        CHECK ((status = 'active') = (released_at IS NULL)),
    CONSTRAINT stock_reservations_consumed_whole
        CHECK (status <> 'consumed' OR consumed_quantity = base_quantity),
    CONSTRAINT stock_reservations_release_reason
        CHECK (status NOT IN ('released', 'expired') OR release_reason IS NOT NULL)
);

-- What one balance has claimed on it (the posting and reserve checks).
CREATE INDEX stock_reservations_balance_idx
    ON stock_reservations (organization_id, location_id, sku_id, batch_id)
    WHERE status = 'active';
-- Reserved per SKU at a site (availability reads).
CREATE INDEX stock_reservations_site_sku_idx
    ON stock_reservations (organization_id, branch_id, sku_id)
    WHERE status = 'active';
-- A document's reservations.
CREATE INDEX stock_reservations_source_idx
    ON stock_reservations (organization_id, source_kind, source_id, source_line);
-- Holds that run out (the expiry job).
CREATE INDEX stock_reservations_due_idx
    ON stock_reservations (expires_at)
    WHERE status = 'active' AND expires_at IS NOT NULL;

-- Open quantity held on each balance by active reservations of batches not expired at the
-- site's local date. A reservation on a batch that has expired holds nothing: the stock can no
-- longer be sold, and the batch may be moved to the expired bucket.
CREATE VIEW stock_reserved AS
SELECT r.organization_id, r.branch_id, r.location_id, r.sku_id, r.batch_id,
       sum(r.base_quantity - r.consumed_quantity)::bigint AS reserved
FROM stock_reservations r
JOIN batches b ON b.id = r.batch_id
JOIN branches br ON br.id = r.branch_id
WHERE r.status = 'active' AND b.expires_on > (now() AT TIME ZONE br.timezone)::date
GROUP BY r.organization_id, r.branch_id, r.location_id, r.sku_id, r.batch_id;

-- Open quantity claimed on one balance (0 for an expired batch).
CREATE FUNCTION balance_reserved(org uuid, loc uuid, sku uuid, batch uuid) RETURNS bigint
    LANGUAGE sql STABLE
    RETURN (SELECT COALESCE(sum(r.base_quantity - r.consumed_quantity), 0)::bigint
            FROM stock_reservations r
            WHERE r.organization_id = org AND r.location_id = loc AND r.sku_id = sku
              AND r.batch_id = batch AND r.status = 'active'
              AND NOT batch_expired(r.batch_id, r.branch_id));

-- ---------------------------------------------------------------------------
-- Guards: a reservation starts active on usable stock, and once closed is history.
-- ---------------------------------------------------------------------------

CREATE FUNCTION guard_stock_reservation() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    kind text;
    live boolean;
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'a reservation is never deleted'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'stock_reservations_fixed';
    END IF;
    IF TG_OP = 'INSERT' THEN
        IF NEW.status <> 'active' OR NEW.consumed_quantity <> 0 THEN
            RAISE EXCEPTION 'a reservation starts active and unconsumed'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_reservations_rules';
        END IF;
        SELECT location_type::text, active INTO kind, live FROM locations WHERE id = NEW.location_id;
        IF kind = 'transit' OR NOT live THEN
            RAISE EXCEPTION 'stock is reserved only at an active store location'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_reservations_rules';
        END IF;
        IF batch_expired(NEW.batch_id, NEW.branch_id) THEN
            RAISE EXCEPTION 'stock of an expired batch is not reserved'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_reservations_rules';
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.status <> 'active' THEN
        RAISE EXCEPTION 'a closed reservation is never changed'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'stock_reservations_fixed';
    END IF;
    IF (NEW.id, NEW.organization_id, NEW.branch_id, NEW.location_id, NEW.sku_id, NEW.batch_id,
        NEW.base_quantity, NEW.source_kind, NEW.source_id, NEW.source_line, NEW.created_by,
        NEW.created_at)
       IS DISTINCT FROM
       (OLD.id, OLD.organization_id, OLD.branch_id, OLD.location_id, OLD.sku_id, OLD.batch_id,
        OLD.base_quantity, OLD.source_kind, OLD.source_id, OLD.source_line, OLD.created_by,
        OLD.created_at)
       OR NEW.consumed_quantity < OLD.consumed_quantity THEN
        RAISE EXCEPTION 'only the status, hold and consumed quantity of a reservation change'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'stock_reservations_fixed';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER stock_reservations_guard BEFORE INSERT OR UPDATE OR DELETE ON stock_reservations
    FOR EACH ROW EXECUTE FUNCTION guard_stock_reservation();
CREATE TRIGGER stock_reservations_not_truncated BEFORE TRUNCATE ON stock_reservations
    FOR EACH STATEMENT EXECUTE FUNCTION guard_stock_ledger();

-- A new claim fits in the balance's available stock with every other active claim. (Updates
-- only lower the open quantity, so they need no check.) The service holds the stock lock, so
-- concurrent reservations are serialized before they reach this check.
CREATE FUNCTION check_stock_reservation() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    on_hand bigint;
BEGIN
    SELECT quantity INTO on_hand FROM stock_balances
    WHERE organization_id = NEW.organization_id AND location_id = NEW.location_id
      AND sku_id = NEW.sku_id AND batch_id = NEW.batch_id AND bucket = 'available';
    IF COALESCE(on_hand, 0) < balance_reserved(NEW.organization_id, NEW.location_id,
                                               NEW.sku_id, NEW.batch_id) THEN
        RAISE EXCEPTION 'reservations exceed the available stock of the batch at the location'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_reservations_within_available';
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER stock_reservations_within_available AFTER INSERT ON stock_reservations
    FOR EACH ROW EXECUTE FUNCTION check_stock_reservation();

-- ---------------------------------------------------------------------------
-- The ledger side: an entry that takes available stock leaves at least what is claimed.
-- Runs after `inventory_entries_apply` (trigger names fire in order), so it sees the new balance.
-- A claim on an expired batch holds nothing (see `stock_reserved`).
-- ---------------------------------------------------------------------------

CREATE FUNCTION check_reserved_stock() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    left_over bigint;
BEGIN
    SELECT quantity INTO left_over FROM stock_balances
    WHERE organization_id = NEW.organization_id AND location_id = NEW.location_id
      AND sku_id = NEW.sku_id AND batch_id = NEW.batch_id AND bucket = 'available';
    IF COALESCE(left_over, 0) < balance_reserved(NEW.organization_id, NEW.location_id,
                                                 NEW.sku_id, NEW.batch_id) THEN
        RAISE EXCEPTION 'the stock is reserved'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_reserved';
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER inventory_entries_reserved AFTER INSERT ON inventory_entries
    FOR EACH ROW WHEN (NEW.quantity < 0 AND NEW.bucket = 'available')
    EXECUTE FUNCTION check_reserved_stock();
