-- Finance phase 8.5 (plan `finance`, rule 6; design F11): collections.
--
-- * Calls stay Telesales' (`sales_calls`): a call or callback now has a purpose, `sales` or
--   `collections`. Collection calls are logged by holders of `finance.collections` at the
--   customer's home branch; they never take an order.
-- * Each customer on the worklist may be assigned to one person holding `finance.collections`
--   (`collection_assignments`, one row per customer, audited).
-- * Promises to pay belong to Finance (`payment_promises`): an amount by a date at most 30 days
--   ahead, the call it was made in, a note. The latest promise of a customer is its current
--   one (`replaced_by` null, one per customer); a new promise replaces it, and one still open
--   then is superseded. Kept, partly kept or broken is worked out from the customer's payments
--   (not reversed) dated from the promise to its date (`payment_promise_paid`); the credit
--   rules job stamps `broken_at` once when the date has passed short.
-- * Collection notes are append-only.

CREATE TYPE sales_call_purpose AS ENUM ('sales', 'collections');

ALTER TABLE sales_calls
    ADD COLUMN purpose sales_call_purpose NOT NULL DEFAULT 'sales',
    ADD CONSTRAINT sales_calls_collections_no_order CHECK (purpose = 'sales' OR order_id IS NULL);

ALTER TABLE sales_callbacks
    ADD COLUMN purpose sales_call_purpose NOT NULL DEFAULT 'sales';

CREATE INDEX sales_calls_collections_idx ON sales_calls (organization_id, customer_id, number DESC)
    WHERE purpose = 'collections';

CREATE TABLE collection_assignments (
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    customer_id     uuid        NOT NULL,
    assignee_id     uuid        NOT NULL REFERENCES users (id),
    assigned_by     uuid        NOT NULL REFERENCES users (id),
    assigned_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, customer_id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id)
);

CREATE INDEX collection_assignments_assignee_idx ON collection_assignments (organization_id, assignee_id);

CREATE TABLE payment_promises (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    customer_id     uuid        NOT NULL,
    amount          numeric     NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    -- The day it was made (Nairobi) and the day it is due: at most 30 days later.
    promised_on     date        NOT NULL,
    due_on          date        NOT NULL,
    call_id         uuid,
    note            text        CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 1000),
    created_by      uuid        NOT NULL REFERENCES users (id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    -- The promise that replaced it; null for the customer's current promise.
    replaced_by     uuid,
    -- Set when it was replaced while still open.
    superseded_at   timestamptz,
    -- Stamped once by the credit rules job when the date passed short.
    broken_at       timestamptz,
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, call_id) REFERENCES sales_calls (organization_id, id),
    -- Checked at commit: the current promise is marked replaced before its successor is
    -- inserted, so there is never a second current one.
    FOREIGN KEY (organization_id, replaced_by) REFERENCES payment_promises (organization_id, id)
        DEFERRABLE INITIALLY DEFERRED,
    CONSTRAINT payment_promises_window CHECK (due_on BETWEEN promised_on AND promised_on + 30),
    CONSTRAINT payment_promises_superseded CHECK (superseded_at IS NULL OR replaced_by IS NOT NULL),
    CONSTRAINT payment_promises_broken CHECK (broken_at IS NULL OR superseded_at IS NULL)
);

-- One current promise per customer.
CREATE UNIQUE INDEX payment_promises_current ON payment_promises (organization_id, customer_id)
    WHERE replaced_by IS NULL;
CREATE INDEX payment_promises_customer_idx ON payment_promises (organization_id, customer_id, created_at DESC);

-- A promise never changes but to be replaced (and superseded) once, or stamped broken once.
CREATE FUNCTION guard_payment_promises() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'promises to pay are never deleted'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'payment_promises_fixed';
    END IF;
    IF (NEW.id, NEW.organization_id, NEW.customer_id, NEW.amount, NEW.promised_on, NEW.due_on,
        NEW.call_id, NEW.note, NEW.created_by, NEW.created_at)
       IS DISTINCT FROM
       (OLD.id, OLD.organization_id, OLD.customer_id, OLD.amount, OLD.promised_on, OLD.due_on,
        OLD.call_id, OLD.note, OLD.created_by, OLD.created_at)
       OR (OLD.replaced_by IS NOT NULL AND NEW.replaced_by IS DISTINCT FROM OLD.replaced_by)
       OR (OLD.superseded_at IS NOT NULL AND NEW.superseded_at IS DISTINCT FROM OLD.superseded_at)
       OR (OLD.broken_at IS NOT NULL AND NEW.broken_at IS DISTINCT FROM OLD.broken_at) THEN
        RAISE EXCEPTION 'a promise to pay does not change'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'payment_promises_fixed';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER payment_promises_guard BEFORE UPDATE OR DELETE ON payment_promises
    FOR EACH ROW EXECUTE FUNCTION guard_payment_promises();

-- What the customer paid from `from` to `to` (both included): payments not reversed, so a
-- bounced cheque does not keep a promise.
CREATE FUNCTION payment_promise_paid(org uuid, customer uuid, from_day date, to_day date)
RETURNS numeric LANGUAGE sql STABLE AS $$
    SELECT coalesce(sum(p.amount), 0)
    FROM customer_payments p
    WHERE p.organization_id = org AND p.customer_id = customer AND p.reversed_at IS NULL
      AND p.payment_date BETWEEN from_day AND to_day;
$$;

CREATE TABLE collection_notes (
    id                 uuid        PRIMARY KEY,
    organization_id    uuid        NOT NULL REFERENCES organizations (id),
    customer_id        uuid        NOT NULL,
    body               text        NOT NULL CHECK (length(btrim(body)) BETWEEN 1 AND 2000),
    -- Collections staff suggest a write-off by a note (gate Q3); finance requests it.
    suggests_write_off boolean     NOT NULL DEFAULT false,
    call_id            uuid,
    created_by         uuid        NOT NULL REFERENCES users (id),
    created_at         timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, call_id) REFERENCES sales_calls (organization_id, id)
);

CREATE INDEX collection_notes_customer_idx ON collection_notes (organization_id, customer_id, created_at DESC);

CREATE FUNCTION guard_collection_notes() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'collection notes are append-only'
        USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'collection_notes_fixed';
END;
$$;

CREATE TRIGGER collection_notes_guard BEFORE UPDATE OR DELETE ON collection_notes
    FOR EACH ROW EXECUTE FUNCTION guard_collection_notes();
