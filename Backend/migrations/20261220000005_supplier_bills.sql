-- Supplier bills matched three ways (plan `finance` phase 4.1; design P2; ADR 0015).
--
-- A bill names one supplier, its invoice number, and lines taken from posted goods receipts of
-- that supplier at one site. Each line keeps the ordered and received figures it was matched
-- against, so the match reads the same after the order changes. Drafts are edited; a bill that
-- needs approval is decided by someone other than its makers; a posted bill is numbered
-- BILL-<year>-<number> (BD-54), points at its Purchases entry and never changes. Nothing is
-- deleted: a cancelled bill releases its receipt lines for another bill.

CREATE TYPE supplier_bill_status AS ENUM ('draft', 'awaiting_approval', 'approved', 'posted', 'cancelled');
CREATE TYPE supplier_bill_decision AS ENUM ('accept', 'pay_received', 'hold', 'dispute');
CREATE TYPE supplier_bill_match AS ENUM ('matched', 'resolved', 'undecided', 'held', 'disputed');

CREATE TABLE supplier_bills (
    id                uuid                 PRIMARY KEY,
    organization_id   uuid                 NOT NULL REFERENCES organizations (id),
    supplier_id       uuid                 NOT NULL,
    -- The receipts' site; the Purchases entry is posted there.
    branch_id         uuid                 NOT NULL,
    -- The supplier's invoice number, as printed.
    supplier_invoice  text                 NOT NULL CHECK (length(btrim(supplier_invoice)) BETWEEN 1 AND 100),
    bill_date         date                 NOT NULL,
    due_date          date                 NOT NULL,
    notes             text                 CHECK (notes IS NULL OR length(btrim(notes)) BETWEEN 1 AND 1000),
    status            supplier_bill_status NOT NULL DEFAULT 'draft',
    -- Worked by the application on every save from the lines and the tax codes in force.
    match_status      supplier_bill_match  NOT NULL,
    exception_count   smallint             NOT NULL CHECK (exception_count >= 0),
    goods_total       numeric              NOT NULL,
    tax_total         numeric              NOT NULL,
    total             numeric              NOT NULL,
    -- Given on posting (BD-54).
    year              smallint,
    number            bigint               CHECK (number > 0),
    entry_id          uuid,
    created_by        uuid                 NOT NULL REFERENCES users (id),
    created_at        timestamptz          NOT NULL DEFAULT now(),
    updated_by        uuid                 NOT NULL REFERENCES users (id),
    updated_at        timestamptz          NOT NULL DEFAULT now(),
    submitted_by      uuid                 REFERENCES users (id),
    submitted_at      timestamptz,
    approved_by       uuid                 REFERENCES users (id),
    approved_at       timestamptz,
    -- The approver's comment on approving, or why it went back to draft.
    decision_comment  text                 CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    posted_by         uuid                 REFERENCES users (id),
    posted_at         timestamptz,
    cancelled_by      uuid                 REFERENCES users (id),
    cancelled_at      timestamptz,
    cancel_reason     text                 CHECK (cancel_reason IS NULL OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    version           integer              NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    CONSTRAINT supplier_bills_number UNIQUE (organization_id, year, number),
    FOREIGN KEY (organization_id, supplier_id) REFERENCES suppliers (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, entry_id) REFERENCES finance_entries (organization_id, id),
    CONSTRAINT supplier_bills_due CHECK (due_date >= bill_date),
    CONSTRAINT supplier_bills_cents CHECK (
        goods_total >= 0 AND tax_total >= 0 AND total = goods_total + tax_total
        AND scale(goods_total) <= 2 AND scale(tax_total) <= 2 AND total < 1e12),
    CONSTRAINT supplier_bills_posted CHECK (
        (status = 'posted') = (year IS NOT NULL AND number IS NOT NULL AND entry_id IS NOT NULL
                               AND posted_by IS NOT NULL AND posted_at IS NOT NULL)),
    CONSTRAINT supplier_bills_year CHECK (year IS NULL OR year = extract(year FROM bill_date)),
    CONSTRAINT supplier_bills_cancelled CHECK (
        (status = 'cancelled') = (cancelled_by IS NOT NULL AND cancelled_at IS NOT NULL AND cancel_reason IS NOT NULL)),
    CONSTRAINT supplier_bills_approved CHECK (
        status NOT IN ('approved') OR (approved_by IS NOT NULL AND approved_at IS NOT NULL)),
    -- Four eyes (the application also refuses the last editor).
    CONSTRAINT supplier_bills_four_eyes CHECK (
        approved_by IS NULL OR (approved_by <> created_by AND approved_by IS DISTINCT FROM submitted_by))
);

-- The same supplier invoice entered twice is a mistake (a cancelled bill frees it).
CREATE UNIQUE INDEX supplier_bills_invoice_once
    ON supplier_bills (organization_id, supplier_id, upper(btrim(supplier_invoice)))
    WHERE status <> 'cancelled';
CREATE INDEX supplier_bills_list_idx ON supplier_bills (organization_id, created_at DESC, id DESC);
CREATE INDEX supplier_bills_due_idx ON supplier_bills (organization_id, due_date) WHERE status = 'posted';

CREATE FUNCTION guard_supplier_bill() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status IN ('posted', 'cancelled') THEN
        RAISE EXCEPTION 'a posted or cancelled supplier bill never changes'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'supplier_bills_fixed';
    END IF;
    IF NEW.organization_id IS DISTINCT FROM OLD.organization_id
       OR NEW.supplier_id IS DISTINCT FROM OLD.supplier_id
       OR NEW.branch_id IS DISTINCT FROM OLD.branch_id
       OR NEW.created_by IS DISTINCT FROM OLD.created_by THEN
        RAISE EXCEPTION 'a supplier bill''s supplier, site and maker never change'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'supplier_bills_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER supplier_bills_fixed BEFORE UPDATE ON supplier_bills
    FOR EACH ROW EXECUTE FUNCTION guard_supplier_bill();
CREATE TRIGGER supplier_bills_no_delete BEFORE DELETE ON supplier_bills
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- One line per receipt line billed, in the order line's unit.
CREATE TABLE supplier_bill_lines (
    bill_id           uuid                   NOT NULL,
    line_no           smallint               NOT NULL CHECK (line_no BETWEEN 1 AND 500),
    organization_id   uuid                   NOT NULL,
    goods_receipt_id  uuid                   NOT NULL,
    receipt_line_no   smallint               NOT NULL,
    purchase_order_id uuid                   NOT NULL,
    order_line_no     smallint               NOT NULL,
    sku_id            uuid                   NOT NULL,
    -- As matched: the order line's quantity, the ordered goods received on the receipt line,
    -- the free goods (never billed) and the prices.
    ordered_quantity  bigint                 NOT NULL CHECK (ordered_quantity > 0),
    received_quantity bigint                 NOT NULL CHECK (received_quantity >= 0),
    bonus_quantity    bigint                 NOT NULL CHECK (bonus_quantity >= 0),
    order_price       numeric(14,2)          CHECK (order_price IS NULL OR order_price > 0),
    receipt_price     numeric(14,2)          CHECK (receipt_price IS NULL OR receipt_price > 0),
    -- As billed, VAT-exclusive per unit; up to 4 places as suppliers print them.
    quantity          bigint                 NOT NULL CHECK (quantity >= 0),
    unit_price        numeric(18,4)          NOT NULL CHECK (unit_price >= 0),
    tax_code          text                   NOT NULL CHECK (tax_code ~ '^[A-Z0-9][A-Z0-9_-]{0,19}$'),
    decision          supplier_bill_decision,
    decision_note     text                   CHECK (decision_note IS NULL OR length(btrim(decision_note)) BETWEEN 1 AND 500),
    -- Set when the bill is cancelled: the receipt line can be billed again.
    released          boolean                NOT NULL DEFAULT false,
    PRIMARY KEY (bill_id, line_no),
    FOREIGN KEY (organization_id, bill_id) REFERENCES supplier_bills (organization_id, id),
    FOREIGN KEY (goods_receipt_id, receipt_line_no) REFERENCES goods_receipt_lines (goods_receipt_id, line_no),
    FOREIGN KEY (purchase_order_id, order_line_no) REFERENCES purchase_order_lines (purchase_order_id, line_no),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id)
);

-- A receipt line is on one live bill at most.
CREATE UNIQUE INDEX supplier_bill_lines_billed_once
    ON supplier_bill_lines (goods_receipt_id, receipt_line_no) WHERE NOT released;

-- Lines change only while their bill is a draft; cancelling only releases them.
CREATE FUNCTION guard_supplier_bill_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    bill_status supplier_bill_status;
    released_only supplier_bill_lines;
BEGIN
    SELECT status INTO bill_status FROM supplier_bills
    WHERE id = COALESCE(NEW.bill_id, OLD.bill_id);
    IF bill_status = 'draft' THEN
        RETURN COALESCE(NEW, OLD);
    END IF;
    IF TG_OP = 'UPDATE' AND bill_status = 'cancelled' AND NOT OLD.released THEN
        released_only := OLD;
        released_only.released := true;
        IF NEW IS NOT DISTINCT FROM released_only THEN
            RETURN NEW;
        END IF;
    END IF;
    RAISE EXCEPTION 'the lines of a supplier bill change only while it is a draft'
        USING ERRCODE = 'check_violation', CONSTRAINT = 'supplier_bill_lines_fixed';
END $$;

CREATE TRIGGER supplier_bill_lines_fixed
    BEFORE INSERT OR UPDATE OR DELETE ON supplier_bill_lines
    FOR EACH ROW EXECUTE FUNCTION guard_supplier_bill_line();
