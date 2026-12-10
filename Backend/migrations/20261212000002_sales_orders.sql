-- Sales slice 2, phase 2 (plan `sales-orders`): sales orders from every channel (BD-15).
--
-- A draft is written and edited freely (whole-draft replace, with its version). Confirming
-- freezes each line's price (agreement → selling branch list → organization list at the
-- customer's level, BD-55; or a price typed by hand), reserves stock earliest expiry first
-- (ADR 0015) and either confirms the order or, when an exception is needed (a price, the
-- credit limit, an expired licence), sends it for approval with a 4-hour hold (BD-08). A second
-- person who did not make the order decides each exception (BD-06). After confirmation a line
-- is never edited: what is left is cancelled with a reason, releasing its reservation.

CREATE TYPE sales_order_status AS ENUM ('draft', 'awaiting_approval', 'confirmed', 'cancelled');
CREATE TYPE sales_order_channel AS ENUM ('phone', 'whatsapp', 'email', 'walk_in', 'other');
CREATE TYPE sales_order_fulfilment AS ENUM ('delivery', 'collect');
CREATE TYPE sales_order_short_action AS ENUM ('backorder', 'cancel');
CREATE TYPE sales_order_exception_kind AS ENUM ('price', 'credit', 'licence');
CREATE TYPE sales_order_exception_status AS ENUM ('pending', 'approved', 'rejected', 'void');

CREATE TABLE sales_order_numbers (
    organization_id uuid    PRIMARY KEY REFERENCES organizations (id),
    last_number     integer NOT NULL CHECK (last_number > 0)
);

CREATE TABLE sales_orders (
    id                    uuid                   PRIMARY KEY,
    organization_id       uuid                   NOT NULL REFERENCES organizations (id),
    number                integer                NOT NULL CHECK (number > 0),
    customer_id           uuid                   NOT NULL,
    -- The selling site: stock is reserved there, prices are its own.
    site_id               uuid                   NOT NULL,
    channel               sales_order_channel    NOT NULL,
    -- The caller's phone number, the email subject, the WhatsApp message …
    source_reference      text                   CHECK (source_reference IS NULL
                                                        OR length(btrim(source_reference)) BETWEEN 1 AND 200),
    fulfilment            sales_order_fulfilment NOT NULL,
    -- A snapshot of the customer's delivery address chosen (rule: snapshots on documents).
    delivery_label        text,
    delivery_address      text,
    delivery_town         text,
    delivery_route_id     uuid,
    requested_delivery_on date,
    note                  text                   CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 1000),
    status                sales_order_status     NOT NULL DEFAULT 'draft',
    -- Everyone who wrote, edited or confirmed it: none of them decides its exceptions.
    makers                uuid[]                 NOT NULL,
    created_by            uuid                   NOT NULL REFERENCES users (id),
    created_at            timestamptz            NOT NULL DEFAULT now(),
    updated_by            uuid                   NOT NULL REFERENCES users (id),
    updated_at            timestamptz            NOT NULL DEFAULT now(),
    -- The latest confirmation, and the customer as confirmed (snapshot).
    confirmed_by          uuid                   REFERENCES users (id),
    confirmed_at          timestamptz,
    customer_code         text,
    customer_name         text,
    price_level           price_level,
    -- While awaiting approval: when the hold on its stock runs out.
    hold_expires_at       timestamptz,
    -- When the last exception was approved (or confirmation needed none).
    approved_at           timestamptz,
    cancelled_by          uuid                   REFERENCES users (id),
    cancelled_at          timestamptz,
    cancel_reason         text                   CHECK (cancel_reason IS NULL
                                                        OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    version               integer                NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, site_id) REFERENCES branches (organization_id, id),
    CONSTRAINT sales_orders_delivery CHECK (
        (fulfilment = 'delivery') = (delivery_address IS NOT NULL)),
    CONSTRAINT sales_orders_confirmed CHECK (
        status IN ('draft', 'cancelled')
        OR (confirmed_by IS NOT NULL AND confirmed_at IS NOT NULL
            AND customer_code IS NOT NULL AND customer_name IS NOT NULL AND price_level IS NOT NULL)),
    CONSTRAINT sales_orders_hold CHECK (
        (status = 'awaiting_approval') = (hold_expires_at IS NOT NULL)),
    CONSTRAINT sales_orders_cancelled CHECK (
        (status = 'cancelled') = (cancelled_at IS NOT NULL AND cancel_reason IS NOT NULL)),
    CONSTRAINT sales_orders_makers CHECK (created_by = ANY (makers))
);

CREATE INDEX sales_orders_status_idx ON sales_orders (organization_id, status, number DESC);
CREATE INDEX sales_orders_site_idx ON sales_orders (organization_id, site_id, number DESC);
CREATE INDEX sales_orders_customer_idx ON sales_orders (organization_id, customer_id, status);
CREATE INDEX sales_orders_creator_idx ON sales_orders (organization_id, created_by, number DESC);

-- Number, customer, site and maker never change; the header only as a draft; the status only
-- along the lifecycle; a cancelled order never changes.
CREATE FUNCTION guard_sales_order() RETURNS trigger LANGUAGE plpgsql AS $$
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
        ('awaiting_approval', 'cancelled'), ('confirmed', 'cancelled')) THEN
        RAISE EXCEPTION 'an order does not go from % to %', OLD.status, NEW.status
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER sales_orders_guard BEFORE UPDATE ON sales_orders
    FOR EACH ROW EXECUTE FUNCTION guard_sales_order();
CREATE TRIGGER sales_orders_no_delete BEFORE DELETE ON sales_orders
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER sales_orders_no_truncate BEFORE TRUNCATE ON sales_orders
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- What is ordered: a SKU in one of its sale units, in whole units.
CREATE TABLE sales_order_lines (
    order_id             uuid                     NOT NULL,
    organization_id      uuid                     NOT NULL,
    line_no              integer                  NOT NULL CHECK (line_no BETWEEN 1 AND 200),
    sku_id               uuid                     NOT NULL,
    unit_code            text                     NOT NULL,
    -- The approved unit version (null: the SKU's base unit) and base units in one unit.
    sku_uom_id           uuid,
    per_unit             bigint                   NOT NULL CHECK (per_unit > 0),
    quantity             bigint                   NOT NULL CHECK (quantity BETWEEN 1 AND 1000000),
    if_short             sales_order_short_action NOT NULL DEFAULT 'backorder',
    -- A price typed by hand, and why (needs `pricing.override` approval).
    override_price       numeric(14,2)            CHECK (override_price IS NULL OR override_price > 0),
    override_reason      text                     CHECK (override_reason IS NULL
                                                         OR length(btrim(override_reason)) BETWEEN 1 AND 500),
    -- Frozen at confirmation: the price per unit, where it came from, the list price it
    -- replaced (an override) and whether it was under the selling site's minimum.
    unit_price           numeric(14,2)            CHECK (unit_price IS NULL OR unit_price > 0),
    price_source         text                     CHECK (price_source IS NULL
                                                         OR price_source IN ('agreement', 'branch', 'organization', 'override')),
    list_price           numeric(14,2),
    below_minimum        boolean,
    -- In units: reserved stock, waiting for stock, cancelled. Their sum never passes the
    -- quantity; after confirmation it equals it.
    reserved_quantity    bigint                   NOT NULL DEFAULT 0 CHECK (reserved_quantity >= 0),
    backordered_quantity bigint                   NOT NULL DEFAULT 0 CHECK (backordered_quantity >= 0),
    cancelled_quantity   bigint                   NOT NULL DEFAULT 0 CHECK (cancelled_quantity >= 0),
    cancel_reason        text                     CHECK (cancel_reason IS NULL
                                                         OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    -- When it was first backordered (the oldest is allocated first, BD-57).
    backordered_at       timestamptz,
    PRIMARY KEY (order_id, line_no),
    CONSTRAINT sales_order_lines_one_per_unit UNIQUE (order_id, sku_id, unit_code),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, sku_id, sku_uom_id) REFERENCES sku_uoms (organization_id, sku_id, id),
    CONSTRAINT sales_order_lines_override_reason CHECK (
        (override_price IS NULL) = (override_reason IS NULL)),
    CONSTRAINT sales_order_lines_priced_together CHECK (
        (unit_price IS NULL) = (price_source IS NULL)),
    CONSTRAINT sales_order_lines_split CHECK (
        reserved_quantity + backordered_quantity + cancelled_quantity <= quantity)
);

CREATE INDEX sales_order_lines_sku_idx ON sales_order_lines (organization_id, sku_id);
CREATE INDEX sales_order_lines_backorder_idx ON sales_order_lines (organization_id, sku_id, backordered_at)
    WHERE backordered_quantity > 0;

-- Rule 8: lines are written while their order is a draft. After that only the split and the
-- frozen price change (confirmation, approval, rejection, cancellation, allocation); what was
-- ordered never does.
CREATE FUNCTION guard_sales_order_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent sales_order_status;
BEGIN
    SELECT status INTO parent FROM sales_orders WHERE id = COALESCE(NEW.order_id, OLD.order_id);
    IF parent = 'draft' THEN
        RETURN COALESCE(NEW, OLD);
    END IF;
    IF TG_OP = 'UPDATE' AND parent IN ('awaiting_approval', 'confirmed')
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

CREATE TRIGGER sales_order_lines_guard BEFORE INSERT OR UPDATE OR DELETE ON sales_order_lines
    FOR EACH ROW EXECUTE FUNCTION guard_sales_order_line();
CREATE TRIGGER sales_order_lines_no_truncate BEFORE TRUNCATE ON sales_order_lines
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- Why an order waits for a second person, and how each was decided.
CREATE TABLE sales_order_exceptions (
    id              uuid                         PRIMARY KEY,
    organization_id uuid                         NOT NULL,
    order_id        uuid                         NOT NULL,
    -- 1, 2 … within the order, across confirmations.
    number          integer                      NOT NULL CHECK (number BETWEEN 1 AND 10000),
    kind            sales_order_exception_kind   NOT NULL,
    -- The line, for a price exception (lines of a draft are replaced, so no foreign key).
    line_no         integer,
    -- The maker's reason.
    reason          text                         NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    -- The figures at the time: the price and list price, the limit and what would be used …
    detail          jsonb                        NOT NULL DEFAULT '{}'::jsonb,
    status          sales_order_exception_status NOT NULL DEFAULT 'pending',
    requested_by    uuid                         NOT NULL REFERENCES users (id),
    requested_at    timestamptz                  NOT NULL DEFAULT now(),
    decided_by      uuid                         REFERENCES users (id),
    decided_at      timestamptz,
    comment         text                         CHECK (comment IS NULL OR length(btrim(comment)) BETWEEN 1 AND 1000),
    UNIQUE (order_id, number),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    CONSTRAINT sales_order_exceptions_line CHECK ((kind = 'price') = (line_no IS NOT NULL)),
    CONSTRAINT sales_order_exceptions_decided CHECK (
        (status IN ('approved', 'rejected')) = (decided_by IS NOT NULL AND decided_at IS NOT NULL)),
    CONSTRAINT sales_order_exceptions_rejection CHECK (status <> 'rejected' OR comment IS NOT NULL)
);

CREATE INDEX sales_order_exceptions_pending_idx ON sales_order_exceptions (organization_id, requested_at)
    WHERE status = 'pending';
CREATE INDEX sales_order_exceptions_decider_idx ON sales_order_exceptions (organization_id, decided_by, decided_at)
    WHERE decided_by IS NOT NULL;

-- Four eyes, held here too: none of the order's makers decides its exceptions; a decided
-- exception never changes; only a pending one is set aside.
CREATE FUNCTION guard_sales_order_exception() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    order_makers uuid[];
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'order exceptions are kept' USING ERRCODE = 'check_violation';
    END IF;
    IF TG_OP = 'UPDATE' THEN
        IF OLD.status <> 'pending' THEN
            RAISE EXCEPTION 'a decided exception never changes' USING ERRCODE = 'check_violation';
        END IF;
        IF (NEW.id, NEW.organization_id, NEW.order_id, NEW.number, NEW.kind, NEW.line_no,
            NEW.reason, NEW.detail, NEW.requested_by, NEW.requested_at)
           IS DISTINCT FROM
           (OLD.id, OLD.organization_id, OLD.order_id, OLD.number, OLD.kind, OLD.line_no,
            OLD.reason, OLD.detail, OLD.requested_by, OLD.requested_at) THEN
            RAISE EXCEPTION 'an exception''s request never changes' USING ERRCODE = 'check_violation';
        END IF;
    END IF;
    IF NEW.decided_by IS NOT NULL THEN
        SELECT makers INTO order_makers FROM sales_orders WHERE id = NEW.order_id;
        IF NEW.decided_by = ANY (order_makers) THEN
            RAISE EXCEPTION 'someone who made the order does not decide its exceptions'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'sales_order_exceptions_four_eyes';
        END IF;
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER sales_order_exceptions_guard BEFORE INSERT OR UPDATE OR DELETE ON sales_order_exceptions
    FOR EACH ROW EXECUTE FUNCTION guard_sales_order_exception();
CREATE TRIGGER sales_order_exceptions_no_truncate BEFORE TRUNCATE ON sales_order_exceptions
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- Rule 9: confirmed and awaiting-approval orders not yet invoiced count against credit, at
-- their frozen prices, for what is not cancelled (no invoices exist before finance).
CREATE FUNCTION customer_open_orders(org uuid, customer uuid) RETURNS numeric
LANGUAGE sql STABLE AS $$
    SELECT COALESCE(sum((l.quantity - l.cancelled_quantity) * l.unit_price), 0)::numeric(16,2)
    FROM sales_orders o
    JOIN sales_order_lines l ON l.order_id = o.id
    WHERE o.organization_id = org AND o.customer_id = customer
      AND o.status IN ('awaiting_approval', 'confirmed')
$$;

-- BD-06: a credit exception is approved by the head of the selling branch or the director;
-- sales supervisors approve price overrides only. `sales.order.approve_exception` (credit and
-- licence exceptions) is therefore the head of branch's (and the super administrator's).
DELETE FROM role_permissions
WHERE role_code = 'sales_supervisor' AND permission_code = 'sales.order.approve_exception';
