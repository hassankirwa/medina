-- Increment 3 core (ADR 0012): the stock ledger. Postings and their entries are the stock
-- authority; balances are kept from them by the database in the same transaction, are never
-- negative and cannot be written any other way. Posted history is never changed.

CREATE TYPE stock_bucket AS ENUM ('available', 'quarantine', 'damaged', 'expired');
CREATE TYPE posting_kind AS ENUM ('receipt', 'issue', 'bucket_move', 'adjustment', 'reversal');
CREATE TYPE expiry_precision AS ENUM ('day', 'month');

-- ---------------------------------------------------------------------------
-- Batches: one manufacturer lot of one SKU.
-- ---------------------------------------------------------------------------

-- Comparison key of a lot number: trimmed, upper case, runs of spaces as one. Nothing else
-- is changed, so "AB 123" and "AB123" stay different lots.
CREATE FUNCTION batch_lot_key(lot text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    RETURN upper(regexp_replace(btrim(lot), '\s+', ' ', 'g'));

CREATE TABLE batches (
    id               uuid             PRIMARY KEY,
    organization_id  uuid             NOT NULL REFERENCES organizations (id),
    sku_id           uuid             NOT NULL,
    -- As printed on the pack.
    lot_number       text             NOT NULL CHECK (length(btrim(lot_number)) BETWEEN 1 AND 100),
    lot_key          text             GENERATED ALWAYS AS (batch_lot_key(lot_number)) STORED,
    -- A month-only expiry is stored as the first day of that month (ADR 0012 §7, BD-09).
    expires_on       date             NOT NULL,
    expiry_precision expiry_precision NOT NULL,
    manufactured_on  date,
    created_by       uuid             NOT NULL REFERENCES users (id),
    created_at       timestamptz      NOT NULL DEFAULT now(),
    CONSTRAINT batches_one_lot_per_sku UNIQUE (organization_id, sku_id, lot_key),
    UNIQUE (organization_id, sku_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    CONSTRAINT batches_month_expiry_first_day
        CHECK (expiry_precision = 'day' OR extract(day FROM expires_on) = 1),
    CONSTRAINT batches_made_before_expiry
        CHECK (manufactured_on IS NULL OR manufactured_on < expires_on)
);

CREATE FUNCTION guard_batches() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a batch is never changed or deleted'
        USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'batches_fixed';
END;
$$;

CREATE TRIGGER batches_fixed BEFORE UPDATE OR DELETE ON batches
    FOR EACH ROW EXECUTE FUNCTION guard_batches();

-- A posting may name a unit version of its SKU only.
ALTER TABLE sku_uoms ADD CONSTRAINT sku_uoms_sku_unit UNIQUE (organization_id, sku_id, id);

-- ---------------------------------------------------------------------------
-- Postings: one stock change of one site (ADR 0006), numbered per site.
-- ---------------------------------------------------------------------------

CREATE TABLE site_posting_sequences (
    organization_id uuid   NOT NULL,
    branch_id       uuid   NOT NULL,
    last_seq        bigint NOT NULL CHECK (last_seq > 0),
    PRIMARY KEY (organization_id, branch_id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id)
);

CREATE TABLE inventory_postings (
    id                  uuid         PRIMARY KEY,
    organization_id     uuid         NOT NULL REFERENCES organizations (id),
    -- The site that owns every location the posting touches.
    branch_id           uuid         NOT NULL,
    -- Assigned by the database: the site's next number, without gaps.
    site_seq            bigint       NOT NULL CHECK (site_seq > 0),
    kind                posting_kind NOT NULL,
    -- The document posted: a goods receipt, an adjustment, the posting a reversal reverses…
    source_type         text         NOT NULL CHECK (source_type ~ '^[a-z][a-z0-9_]{0,49}$'),
    source_id           uuid         NOT NULL,
    reason              text         CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 500),
    reverses_posting_id uuid,
    posted_by           uuid         NOT NULL REFERENCES users (id),
    session_id          text,
    request_id          text,
    posted_at           timestamptz  NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, branch_id, id),
    CONSTRAINT inventory_postings_site_seq UNIQUE (organization_id, branch_id, site_seq),
    CONSTRAINT inventory_postings_source_once UNIQUE (organization_id, source_type, source_id),
    CONSTRAINT inventory_postings_reversed_once UNIQUE (reverses_posting_id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, branch_id, reverses_posting_id)
        REFERENCES inventory_postings (organization_id, branch_id, id),
    CONSTRAINT inventory_postings_reversal_names_one
        CHECK ((kind = 'reversal') = (reverses_posting_id IS NOT NULL)),
    CONSTRAINT inventory_postings_reversal_source
        CHECK (kind <> 'reversal' OR (source_type = 'posting_reversal' AND source_id = reverses_posting_id)),
    CONSTRAINT inventory_postings_reason_required
        CHECK (kind NOT IN ('adjustment', 'reversal') OR reason IS NOT NULL)
);

CREATE INDEX inventory_postings_site_idx ON inventory_postings (organization_id, branch_id, posted_at);

-- Numbers the posting and opens it for its entries, which may only be added in the same
-- transaction (so the rule check at commit sees every entry).
CREATE FUNCTION number_inventory_posting() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO site_posting_sequences AS s (organization_id, branch_id, last_seq)
    VALUES (NEW.organization_id, NEW.branch_id, 1)
    ON CONFLICT (organization_id, branch_id) DO UPDATE SET last_seq = s.last_seq + 1
    RETURNING last_seq INTO NEW.site_seq;
    PERFORM set_config('medina.open_posting', NEW.id::text, true);
    RETURN NEW;
END;
$$;

CREATE TRIGGER inventory_postings_number BEFORE INSERT ON inventory_postings
    FOR EACH ROW EXECUTE FUNCTION number_inventory_posting();

-- ---------------------------------------------------------------------------
-- Entries: signed base quantities by location, SKU, batch and bucket.
-- ---------------------------------------------------------------------------

CREATE TABLE inventory_entries (
    posting_id         uuid         NOT NULL,
    line_no            smallint     NOT NULL CHECK (line_no BETWEEN 1 AND 500),
    organization_id    uuid         NOT NULL,
    branch_id          uuid         NOT NULL,
    location_id        uuid         NOT NULL,
    sku_id             uuid         NOT NULL,
    batch_id           uuid         NOT NULL,
    bucket             stock_bucket NOT NULL,
    -- Base units: positive adds, negative takes.
    quantity           bigint       NOT NULL CHECK (quantity <> 0),
    -- What was entered, and the factor used (ADR 0010): one entered unit is
    -- numerator / denominator base units.
    entered_quantity   bigint       NOT NULL CHECK (entered_quantity > 0),
    entered_unit       text         NOT NULL,
    sku_uom_id         uuid,
    factor_numerator   integer      NOT NULL CHECK (factor_numerator > 0),
    factor_denominator integer      NOT NULL CHECK (factor_denominator > 0),
    PRIMARY KEY (posting_id, line_no),
    CONSTRAINT inventory_entries_one_line_per_balance
        UNIQUE (posting_id, location_id, sku_id, batch_id, bucket),
    -- Same site as the posting, and the location belongs to that site.
    FOREIGN KEY (organization_id, branch_id, posting_id)
        REFERENCES inventory_postings (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, branch_id, location_id)
        REFERENCES locations (organization_id, branch_id, id),
    -- The batch is of this SKU, and the unit version too.
    FOREIGN KEY (organization_id, sku_id, batch_id) REFERENCES batches (organization_id, sku_id, id),
    FOREIGN KEY (organization_id, sku_id, sku_uom_id) REFERENCES sku_uoms (organization_id, sku_id, id),
    CONSTRAINT inventory_entries_exact_conversion
        CHECK (abs(quantity::numeric) * factor_denominator = entered_quantity::numeric * factor_numerator),
    CONSTRAINT inventory_entries_base_unit_factor
        CHECK (sku_uom_id IS NOT NULL OR (factor_numerator = 1 AND factor_denominator = 1))
);

CREATE INDEX inventory_entries_stock_idx
    ON inventory_entries (organization_id, sku_id, batch_id, location_id);

-- ---------------------------------------------------------------------------
-- Balances: kept by the database from the entries.
-- ---------------------------------------------------------------------------

CREATE TABLE stock_balances (
    organization_id uuid         NOT NULL,
    branch_id       uuid         NOT NULL,
    location_id     uuid         NOT NULL,
    sku_id          uuid         NOT NULL,
    batch_id        uuid         NOT NULL,
    bucket          stock_bucket NOT NULL,
    quantity        bigint       NOT NULL,
    last_posting_id uuid         NOT NULL,
    updated_at      timestamptz  NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, location_id, sku_id, batch_id, bucket),
    CONSTRAINT stock_balances_not_negative CHECK (quantity >= 0),
    FOREIGN KEY (organization_id, branch_id, location_id)
        REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, sku_id, batch_id) REFERENCES batches (organization_id, sku_id, id)
);

CREATE INDEX stock_balances_sku_idx ON stock_balances (organization_id, sku_id, branch_id);

-- An entry goes into its balance. An addition creates the row if needed; a withdrawal needs
-- the row, and the check constraint refuses a result below zero. Concurrent postings on one
-- balance wait for its row lock, so they cannot both take the last units.
CREATE FUNCTION apply_inventory_entry() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.quantity > 0 THEN
        INSERT INTO stock_balances AS b (organization_id, branch_id, location_id, sku_id,
                                         batch_id, bucket, quantity, last_posting_id)
        VALUES (NEW.organization_id, NEW.branch_id, NEW.location_id, NEW.sku_id,
                NEW.batch_id, NEW.bucket, NEW.quantity, NEW.posting_id)
        ON CONFLICT (organization_id, location_id, sku_id, batch_id, bucket) DO UPDATE
            SET quantity = b.quantity + EXCLUDED.quantity,
                last_posting_id = EXCLUDED.last_posting_id,
                updated_at = now();
    ELSE
        UPDATE stock_balances
        SET quantity = quantity + NEW.quantity, last_posting_id = NEW.posting_id, updated_at = now()
        WHERE organization_id = NEW.organization_id AND location_id = NEW.location_id
          AND sku_id = NEW.sku_id AND batch_id = NEW.batch_id AND bucket = NEW.bucket;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'not enough stock'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'stock_balances_not_negative';
        END IF;
    END IF;
    RETURN NULL;
END;
$$;

CREATE FUNCTION open_inventory_entry() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF current_setting('medina.open_posting', true) IS DISTINCT FROM NEW.posting_id::text THEN
        RAISE EXCEPTION 'entries are added only with their posting'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'inventory_entries_with_posting';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER inventory_entries_open BEFORE INSERT ON inventory_entries
    FOR EACH ROW EXECUTE FUNCTION open_inventory_entry();
CREATE TRIGGER inventory_entries_apply AFTER INSERT ON inventory_entries
    FOR EACH ROW EXECUTE FUNCTION apply_inventory_entry();

-- ---------------------------------------------------------------------------
-- Posted history is fixed; balances and site numbers change only through postings.
-- ---------------------------------------------------------------------------

CREATE FUNCTION guard_stock_ledger() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION '% is posted history and is never changed', TG_TABLE_NAME
        USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'stock_ledger_fixed';
END;
$$;

CREATE TRIGGER inventory_postings_fixed BEFORE UPDATE OR DELETE ON inventory_postings
    FOR EACH ROW EXECUTE FUNCTION guard_stock_ledger();
CREATE TRIGGER inventory_postings_not_truncated BEFORE TRUNCATE ON inventory_postings
    FOR EACH STATEMENT EXECUTE FUNCTION guard_stock_ledger();
CREATE TRIGGER inventory_entries_fixed BEFORE UPDATE OR DELETE ON inventory_entries
    FOR EACH ROW EXECUTE FUNCTION guard_stock_ledger();
CREATE TRIGGER inventory_entries_not_truncated BEFORE TRUNCATE ON inventory_entries
    FOR EACH STATEMENT EXECUTE FUNCTION guard_stock_ledger();

-- Writes are allowed only from inside another trigger (an entry or a posting being added).
CREATE FUNCTION guard_ledger_projection() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF pg_trigger_depth() < 2 THEN
        RAISE EXCEPTION '% changes only through postings', TG_TABLE_NAME
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'stock_ledger_projection';
    END IF;
    IF TG_OP = 'DELETE' THEN
        RETURN OLD;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER stock_balances_through_postings BEFORE INSERT OR UPDATE OR DELETE ON stock_balances
    FOR EACH ROW EXECUTE FUNCTION guard_ledger_projection();
CREATE TRIGGER stock_balances_not_truncated BEFORE TRUNCATE ON stock_balances
    FOR EACH STATEMENT EXECUTE FUNCTION guard_stock_ledger();
CREATE TRIGGER site_posting_sequences_through_postings
    BEFORE INSERT OR UPDATE OR DELETE ON site_posting_sequences
    FOR EACH ROW EXECUTE FUNCTION guard_ledger_projection();
CREATE TRIGGER site_posting_sequences_not_truncated BEFORE TRUNCATE ON site_posting_sequences
    FOR EACH STATEMENT EXECUTE FUNCTION guard_stock_ledger();

-- ---------------------------------------------------------------------------
-- Posting rules (ADR 0012 §3), checked when the transaction commits.
-- ---------------------------------------------------------------------------

-- A batch is usable while the site's local date is before its expiry date.
CREATE FUNCTION batch_expired(batch uuid, site uuid) RETURNS boolean
    LANGUAGE sql STABLE
    RETURN (SELECT b.expires_on <= (now() AT TIME ZONE s.timezone)::date
            FROM batches b, branches s
            WHERE b.id = batch AND s.id = site);

CREATE FUNCTION check_inventory_posting() RETURNS trigger LANGUAGE plpgsql AS $$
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
    ELSIF NEW.kind = 'reversal' AND EXISTS (
            SELECT 1 FROM inventory_postings WHERE id = NEW.reverses_posting_id AND kind = 'reversal') THEN
        broken := 'a reversal is not reversed';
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

CREATE CONSTRAINT TRIGGER inventory_postings_rules AFTER INSERT ON inventory_postings
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION check_inventory_posting();

-- ---------------------------------------------------------------------------
-- Reconciliation: every balance whose ledger sum differs (none, when all is well).
-- ---------------------------------------------------------------------------

CREATE FUNCTION stock_ledger_differences(org uuid)
    RETURNS TABLE (location_id uuid, sku_id uuid, batch_id uuid, bucket stock_bucket,
                   ledger_quantity numeric, balance_quantity bigint)
    LANGUAGE sql STABLE AS $$
    SELECT location_id, sku_id, batch_id, bucket,
           coalesce(e.total, 0), coalesce(b.quantity, 0)
    FROM (SELECT location_id, sku_id, batch_id, bucket, sum(quantity) AS total
          FROM inventory_entries WHERE organization_id = org
          GROUP BY location_id, sku_id, batch_id, bucket) e
    FULL JOIN (SELECT location_id, sku_id, batch_id, bucket, quantity
               FROM stock_balances WHERE organization_id = org) b
        USING (location_id, sku_id, batch_id, bucket)
    WHERE coalesce(e.total, 0) <> coalesce(b.quantity, 0)
$$;
