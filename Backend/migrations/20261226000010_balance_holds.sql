-- Finance F3 (plan `finance-revision` 4.2 to 4.6, 9): balance holds.
--
-- A salesperson sets a customer's confirmed money aside for one order ("Use balance"). When
-- the order's invoice is issued, the money is matched to it in the same transaction, up to
-- what the invoice owes; the rest waits for the order's next invoice. Cancelling or reducing
-- the order gives back what no longer fits. Money received at another branch, or used while
-- the customer has an overdue invoice, waits for a second person first.
--
-- The guards that do not depend on the application:
-- - Live holds on a credit line never exceed its balance due. Every finance match lowers a
--   balance due through `apply_finance_match`, so a match that would use held money (finance
--   re-allocating, a manual match, a payment's reversal) is refused unless the hold is
--   applied or released first. Two people holding the same money at once queue on the open
--   item's row lock: the second sees the first and is refused.
-- - A hold's customer is the credit line's and the order's.
-- - A hold that needs a confirmation is live only once someone confirmed it, and records
--   whether they were the person who asked.
-- - Whenever an order changes (cancelled, a line cancelled, delivered short), its live holds
--   are cut down to what is still to be invoiced, newest first.

INSERT INTO permissions (code, scope, description) VALUES
    ('customers.balance.use', 'branch',
     'Use a customer''s confirmed balance on an order or an unpaid invoice of the branch'),
    ('customers.balance.approve', 'branch',
     'Confirm the use of a customer''s balance received at another branch (Balance approver)'),
    ('customers.balance.override', 'branch',
     'Allow a customer''s balance on a new order while they have overdue invoices (never one''s own request)');

-- A small role an admin can give a salesperson so they may confirm cross-branch use (FR8).
INSERT INTO roles (code, name, description) VALUES
    ('balance_approver', 'Balance approver',
     'Confirms the use of a customer''s balance received at another branch');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('sales_clerk', 'customers.balance.use'),
    ('telesales_agent', 'customers.balance.use'),
    ('branch_manager', 'customers.balance.use'),
    ('finance_officer', 'customers.balance.use'),
    ('branch_manager', 'customers.balance.approve'),
    ('director', 'customers.balance.approve'),
    ('balance_approver', 'customers.balance.approve'),
    ('branch_manager', 'customers.balance.override'),
    ('director', 'customers.balance.override');

CREATE TYPE customer_balance_hold_status AS ENUM ('awaiting_approval', 'held', 'applied', 'released');

CREATE TABLE customer_balance_holds (
    id                  uuid        PRIMARY KEY,
    organization_id     uuid        NOT NULL REFERENCES organizations (id),
    customer_id         uuid        NOT NULL,
    order_id            uuid        NOT NULL,
    -- The credit it comes from: a payment's or a credit note's open item on Receivables.
    source_line_id      uuid        NOT NULL,
    amount              numeric     NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    applied_amount      numeric     NOT NULL DEFAULT 0 CHECK (applied_amount >= 0 AND scale(applied_amount) <= 2),
    released_amount     numeric     NOT NULL DEFAULT 0 CHECK (released_amount >= 0 AND scale(released_amount) <= 2),
    status              customer_balance_hold_status NOT NULL,
    -- Where the money was received (NULL: not known, treated as another branch) and where the
    -- order sells.
    receiving_branch_id uuid,
    selling_branch_id   uuid        NOT NULL,
    cross_branch        boolean     NOT NULL,
    -- The customer had an overdue invoice when it was asked for (4.2.9).
    overdue             boolean     NOT NULL DEFAULT false,
    request_reason      text        CHECK (request_reason IS NULL OR length(btrim(request_reason)) BETWEEN 1 AND 500),
    -- Who at the customer agreed (FR1).
    agreed_by           text        NOT NULL CHECK (length(btrim(agreed_by)) BETWEEN 1 AND 200),
    requested_by        uuid        NOT NULL REFERENCES users (id),
    requested_at        timestamptz NOT NULL DEFAULT now(),
    approved_by         uuid        REFERENCES users (id),
    approved_at         timestamptz,
    self_approved       boolean,
    released_by         uuid        REFERENCES users (id),
    released_at         timestamptz,
    release_reason      text        CHECK (release_reason IS NULL OR length(btrim(release_reason)) BETWEEN 1 AND 500),
    version             integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    FOREIGN KEY (organization_id, source_line_id) REFERENCES finance_open_items (organization_id, line_id),
    FOREIGN KEY (organization_id, selling_branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT customer_balance_holds_parts CHECK (applied_amount + released_amount <= amount),
    CONSTRAINT customer_balance_holds_finished CHECK (
        (status IN ('applied', 'released')) = (applied_amount + released_amount = amount)),
    CONSTRAINT customer_balance_holds_applied CHECK (
        status <> 'applied' OR applied_amount > 0),
    CONSTRAINT customer_balance_holds_waiting CHECK (
        status <> 'awaiting_approval' OR (approved_by IS NULL AND applied_amount = 0)),
    -- Needing a confirmation, it is held or applied only once someone gave it.
    CONSTRAINT customer_balance_holds_confirmed CHECK (
        NOT (cross_branch OR overdue) OR status IN ('awaiting_approval', 'released')
        OR approved_by IS NOT NULL),
    CONSTRAINT customer_balance_holds_approval CHECK (
        (approved_by IS NULL) = (approved_at IS NULL)
        AND (approved_by IS NULL) = (self_approved IS NULL)
        AND (approved_by IS NULL OR self_approved = (approved_by = requested_by))),
    -- An overdue customer's hold is confirmed by someone else (4.2.9; permissions table).
    CONSTRAINT customer_balance_holds_overdue_other CHECK (
        NOT overdue OR approved_by IS NULL OR approved_by <> requested_by),
    CONSTRAINT customer_balance_holds_overdue_reason CHECK (NOT overdue OR request_reason IS NOT NULL),
    CONSTRAINT customer_balance_holds_released CHECK (
        (released_amount = 0) = (release_reason IS NULL) AND (release_reason IS NULL) = (released_at IS NULL))
);

CREATE INDEX customer_balance_holds_line_idx ON customer_balance_holds (source_line_id)
    WHERE status IN ('awaiting_approval', 'held');
CREATE INDEX customer_balance_holds_order_idx ON customer_balance_holds (order_id);
CREATE INDEX customer_balance_holds_customer_idx ON customer_balance_holds (organization_id, customer_id, requested_at DESC);
CREATE INDEX customer_balance_holds_waiting_idx ON customer_balance_holds (organization_id, selling_branch_id)
    WHERE status = 'awaiting_approval';

-- Each use of a hold on an issued invoice: the match it made (4.2.4).
CREATE TABLE customer_balance_hold_uses (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    hold_id         uuid        NOT NULL,
    invoice_id      uuid        NOT NULL,
    match_id        uuid        NOT NULL,
    amount          numeric     NOT NULL CHECK (amount > 0 AND scale(amount) <= 2),
    used_at         timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, hold_id) REFERENCES customer_balance_holds (organization_id, id),
    FOREIGN KEY (organization_id, invoice_id) REFERENCES sales_invoices (organization_id, id),
    FOREIGN KEY (organization_id, match_id) REFERENCES finance_matches (organization_id, id),
    UNIQUE (match_id)
);

CREATE INDEX customer_balance_hold_uses_hold_idx ON customer_balance_hold_uses (hold_id);

CREATE TRIGGER customer_balance_hold_uses_fixed BEFORE UPDATE OR DELETE ON customer_balance_hold_uses
    FOR EACH ROW EXECUTE FUNCTION guard_finance_ledger();

-- What is still held on a credit line.
CREATE FUNCTION customer_balance_held_on(line uuid) RETURNS numeric LANGUAGE sql STABLE AS $$
    SELECT COALESCE(sum(amount - applied_amount - released_amount), 0)
    FROM customer_balance_holds
    WHERE source_line_id = line AND status IN ('awaiting_approval', 'held')
$$;

-- Refuses when the live holds on a credit line are more than its balance due. The caller holds
-- the open item's row lock.
CREATE FUNCTION check_customer_balance_held(line uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE
    due numeric;
BEGIN
    SELECT balance_due INTO due FROM finance_open_items WHERE line_id = line;
    IF customer_balance_held_on(line) > due THEN
        RAISE EXCEPTION 'this money is held for an order: release the hold first'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'customer_balance_holds_within';
    END IF;
END;
$$;

-- A new or changed hold: its credit line is the customer's, on Receivables, and the order is
-- the customer's; then what is held still fits.
CREATE FUNCTION check_customer_balance_hold() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    item finance_open_items;
    kind finance_account_kind;
    buyer uuid;
BEGIN
    SELECT * INTO item FROM finance_open_items WHERE line_id = NEW.source_line_id FOR UPDATE;
    SELECT a.kind INTO kind FROM finance_accounts a WHERE a.id = item.account_id;
    SELECT customer_id INTO buyer FROM sales_orders WHERE id = NEW.order_id;
    IF item.side <> 'credit' OR kind <> 'receivable'
       OR item.customer_id IS DISTINCT FROM NEW.customer_id
       OR buyer IS DISTINCT FROM NEW.customer_id THEN
        RAISE EXCEPTION 'a balance hold takes the customer''s own money for the customer''s own order'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'customer_balance_holds_customer';
    END IF;
    IF TG_OP = 'UPDATE' AND (NEW.customer_id, NEW.order_id, NEW.source_line_id, NEW.amount,
                             NEW.requested_by, NEW.requested_at, NEW.cross_branch, NEW.overdue)
                            IS DISTINCT FROM
                            (OLD.customer_id, OLD.order_id, OLD.source_line_id, OLD.amount,
                             OLD.requested_by, OLD.requested_at, OLD.cross_branch, OLD.overdue) THEN
        RAISE EXCEPTION 'a balance hold''s request is never changed'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'customer_balance_holds_fixed';
    END IF;
    IF TG_OP = 'UPDATE' AND (NEW.applied_amount < OLD.applied_amount
                             OR NEW.released_amount < OLD.released_amount
                             OR OLD.status IN ('applied', 'released')) THEN
        RAISE EXCEPTION 'a finished hold, or what a hold used or gave back, is never changed'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'customer_balance_holds_fixed';
    END IF;
    PERFORM check_customer_balance_held(NEW.source_line_id);
    RETURN NULL;
END;
$$;

CREATE TRIGGER customer_balance_holds_check AFTER INSERT OR UPDATE ON customer_balance_holds
    FOR EACH ROW EXECUTE FUNCTION check_customer_balance_hold();
CREATE TRIGGER customer_balance_holds_not_deleted BEFORE DELETE ON customer_balance_holds
    FOR EACH ROW EXECUTE FUNCTION guard_finance_ledger();

-- A credit line's balance due falling (a match) below what is held on it is refused.
CREATE FUNCTION check_customer_balance_due() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM check_customer_balance_held(NEW.line_id);
    RETURN NULL;
END;
$$;

CREATE TRIGGER finance_open_items_held AFTER UPDATE OF balance_due ON finance_open_items
    FOR EACH ROW WHEN (NEW.side = 'credit' AND NEW.balance_due < OLD.balance_due)
    EXECUTE FUNCTION check_customer_balance_due();

-- One order's value still to be invoiced, VAT included: what is open (not cancelled, not
-- delivered), plus what was delivered and is on no issued invoice. The same sums as
-- `customer_open_orders_except`, for one order.
CREATE FUNCTION sales_order_uninvoiced_value(org uuid, ord uuid) RETURNS numeric
LANGUAGE sql STABLE AS $$
    SELECT (
        COALESCE((
            SELECT sum(x.net + round(x.net * finance_sales_vat_rate(org, s.product_id,
                                         (now() AT TIME ZONE 'Africa/Nairobi')::date) / 100, 2))
            FROM (SELECT (l.quantity - l.cancelled_quantity - l.delivered_quantity)
                         * COALESCE(l.unit_price, 0) AS net, l.sku_id
                  FROM sales_orders o JOIN sales_order_lines l ON l.order_id = o.id
                  WHERE o.organization_id = org AND o.id = ord
                    AND o.status NOT IN ('draft', 'cancelled')) x
            JOIN skus s ON s.id = x.sku_id
        ), 0)
        + COALESCE((
            SELECT sum(x.net + round(x.net * finance_sales_vat_rate(org, s.product_id, x.delivered_on) / 100, 2))
            FROM (SELECT d.quantity * l.unit_price AS net, l.sku_id, d.delivered_on
                  FROM sales_deliveries d
                  JOIN sales_orders o ON o.id = d.order_id
                  JOIN sales_order_lines l ON l.order_id = d.order_id AND l.line_no = d.line_no
                  WHERE o.organization_id = org AND o.id = ord
                    AND NOT EXISTS (
                        SELECT 1 FROM sales_invoice_lines il
                        JOIN sales_invoices i ON i.id = il.invoice_id
                        WHERE il.delivery_id = d.id AND il.released_at IS NULL
                          AND i.status = 'issued')
                    AND NOT sales_delivery_billed_before(org, o.customer_id, d.delivered_on)) x
            JOIN skus s ON s.id = x.sku_id
        ), 0)
    )::numeric(16,2)
$$;

-- Cuts an order's live holds down to what is still to be invoiced (nothing, once it is
-- cancelled), newest first, and writes an audit event for each. `by` NULL: the worker.
CREATE FUNCTION fit_customer_balance_holds(ord uuid, by_user uuid, why text) RETURNS void
LANGUAGE plpgsql AS $$
DECLARE
    org uuid;
    state sales_order_status;
    room numeric;
    excess numeric;
    h customer_balance_holds;
    cut numeric;
    left_over numeric;
BEGIN
    SELECT organization_id, status INTO org, state FROM sales_orders WHERE id = ord;
    IF NOT EXISTS (SELECT 1 FROM customer_balance_holds
                   WHERE order_id = ord AND status IN ('awaiting_approval', 'held')) THEN
        RETURN;
    END IF;
    room := CASE WHEN state = 'cancelled' THEN 0 ELSE sales_order_uninvoiced_value(org, ord) END;
    SELECT COALESCE(sum(amount - applied_amount - released_amount), 0) - room INTO excess
    FROM customer_balance_holds WHERE order_id = ord AND status IN ('awaiting_approval', 'held');
    FOR h IN SELECT * FROM customer_balance_holds
             WHERE order_id = ord AND status IN ('awaiting_approval', 'held')
             ORDER BY requested_at DESC, id DESC FOR UPDATE LOOP
        EXIT WHEN excess <= 0;
        left_over := h.amount - h.applied_amount - h.released_amount;
        cut := LEAST(left_over, excess);
        UPDATE customer_balance_holds
        SET released_amount = released_amount + cut,
            status = CASE WHEN cut < left_over THEN status
                          WHEN applied_amount > 0 THEN 'applied'::customer_balance_hold_status
                          ELSE 'released'::customer_balance_hold_status END,
            released_by = COALESCE(by_user, released_by),
            released_at = now(),
            release_reason = left(COALESCE(why, 'the order changed'), 500),
            version = version + 1
        WHERE id = h.id;
        INSERT INTO audit_events (id, organization_id, actor_type, actor_user_id, actor_label,
                                  action, object_type, object_id, reason, changes)
        VALUES (gen_random_uuid(), org,
                CASE WHEN by_user IS NULL THEN 'service'::actor_type ELSE 'user'::actor_type END,
                by_user, CASE WHEN by_user IS NULL THEN 'medina-worker' END,
                'customers.balance_hold.released', 'customer_balance_hold', h.id,
                left(COALESCE(why, 'the order changed'), 2000),
                jsonb_build_object('order_id', ord, 'released', cut::text,
                                   'still_held', (left_over - cut)::text));
        excess := excess - cut;
    END LOOP;
END;
$$;

-- Every change to an order (cancelled, a line cancelled, delivered short, its progress) fits
-- its holds in the same transaction (4.2.6).
CREATE FUNCTION sales_orders_fit_holds() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM fit_customer_balance_holds(NEW.id, NEW.updated_by,
        CASE WHEN NEW.status = 'cancelled' THEN COALESCE(NEW.cancel_reason, 'the order was cancelled')
             ELSE 'the order was reduced' END);
    RETURN NULL;
END;
$$;

CREATE TRIGGER sales_orders_fit_holds AFTER UPDATE ON sales_orders
    FOR EACH ROW WHEN (NEW.version <> OLD.version)
    EXECUTE FUNCTION sales_orders_fit_holds();
