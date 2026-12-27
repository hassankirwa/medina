-- Finance F4, plan `finance-revision` section 6: Take payment.
--
-- One step at the counter pays one order with the customer's balance, M-Pesa payments
-- (confirmed by their codes) and cash, all or nothing, and gives one receipt
-- (PT-<branch code>-000001). Each M-Pesa or cash line is an ordinary customer payment left
-- unallocated; the order's balance holds then set the money aside for it, so the invoice
-- takes it when issued (F3). Undoing a receipt (with a reason, never after hand-over)
-- releases its holds: the money stays on the customer's account.

CREATE TABLE payment_taking_numbers (
    organization_id uuid    NOT NULL,
    branch_id       uuid    NOT NULL,
    last_number     integer NOT NULL CHECK (last_number > 0),
    PRIMARY KEY (organization_id, branch_id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id)
);

CREATE TABLE payment_takings (
    id              uuid          PRIMARY KEY,
    organization_id uuid          NOT NULL REFERENCES organizations (id),
    branch_id       uuid          NOT NULL,
    number          integer       NOT NULL CHECK (number > 0),
    -- PT-MAIN-000001.
    reference       text          NOT NULL CHECK (reference ~ '^PT-[A-Z0-9_-]{1,20}-[0-9]{6,}$'),
    order_id        uuid          NOT NULL,
    customer_id     uuid          NOT NULL,
    -- What the order still had to pay, VAT included, when the step was taken.
    due             numeric(14,2) NOT NULL CHECK (due > 0),
    change_given    numeric(14,2) NOT NULL DEFAULT 0 CHECK (change_given >= 0),
    on_account      numeric(14,2) NOT NULL DEFAULT 0 CHECK (on_account >= 0),
    status          text          NOT NULL DEFAULT 'taken' CHECK (status IN ('taken', 'undone')),
    taken_by        uuid          NOT NULL REFERENCES users (id),
    taken_at        timestamptz   NOT NULL DEFAULT now(),
    undone_by       uuid          REFERENCES users (id),
    undone_at       timestamptz,
    undo_reason     text          CHECK (undo_reason IS NULL OR length(btrim(undo_reason)) BETWEEN 1 AND 500),
    version         integer       NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, branch_id, number),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    CONSTRAINT payment_takings_undone CHECK (
        (status = 'undone') = (undone_by IS NOT NULL AND undone_at IS NOT NULL AND undo_reason IS NOT NULL))
);

CREATE INDEX payment_takings_order ON payment_takings (organization_id, order_id);
CREATE INDEX payment_takings_branch_day ON payment_takings (organization_id, branch_id, taken_at);

CREATE TABLE payment_taking_lines (
    taking_id       uuid          NOT NULL REFERENCES payment_takings (id),
    line_no         smallint      NOT NULL CHECK (line_no BETWEEN 1 AND 20),
    organization_id uuid          NOT NULL,
    method          text          NOT NULL CHECK (method IN ('balance', 'mpesa', 'cash')),
    -- Recorded as a payment (M-Pesa: what arrived; cash: handed over less change given back);
    -- for the balance, what was used.
    amount          numeric(14,2) NOT NULL CHECK (amount > 0),
    -- Of it, set aside for the order.
    held            numeric(14,2) NOT NULL CHECK (held >= 0 AND held <= amount),
    -- Cash handed over.
    tendered        numeric(14,2) CHECK (tendered IS NULL OR tendered >= amount),
    payment_id      uuid          REFERENCES customer_payments (id),
    receipt_id      uuid          REFERENCES payment_receipts (id),
    PRIMARY KEY (taking_id, line_no),
    CONSTRAINT payment_taking_lines_payment CHECK ((method = 'balance') = (payment_id IS NULL)),
    CONSTRAINT payment_taking_lines_receipt CHECK ((method = 'mpesa') = (receipt_id IS NOT NULL)),
    CONSTRAINT payment_taking_lines_tendered CHECK ((method = 'cash') = (tendered IS NOT NULL))
);

CREATE TABLE payment_taking_holds (
    taking_id uuid NOT NULL REFERENCES payment_takings (id),
    hold_id   uuid NOT NULL REFERENCES customer_balance_holds (id),
    PRIMARY KEY (taking_id, hold_id)
);

-- A receipt is kept: lines never change, a receipt is only undone.
CREATE FUNCTION guard_payment_taking() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'payment receipts are kept' USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status = 'undone' THEN
        RAISE EXCEPTION 'an undone receipt never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.order_id <> OLD.order_id OR NEW.customer_id <> OLD.customer_id
       OR NEW.due <> OLD.due OR NEW.reference <> OLD.reference THEN
        RAISE EXCEPTION 'a receipt is undone, not edited' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER payment_takings_guard BEFORE UPDATE OR DELETE ON payment_takings
    FOR EACH ROW EXECUTE FUNCTION guard_payment_taking();

CREATE FUNCTION guard_payment_taking_line() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'receipt lines never change' USING ERRCODE = 'check_violation';
END $$;

CREATE TRIGGER payment_taking_lines_guard BEFORE UPDATE OR DELETE ON payment_taking_lines
    FOR EACH ROW EXECUTE FUNCTION guard_payment_taking_line();
