-- Increment 7 core, step 7.3 (ADR 0013): goods receipts.
--
-- A receiving clerk records what arrived against one issued purchase order, at one location
-- of its receiving site, with the supplier's document number and each lot as printed. Posting
-- the receipt puts everything into quarantine through the stock ledger, adds the quantities to
-- the order lines and moves the order's status, all in one transaction.

CREATE TYPE goods_receipt_status AS ENUM ('draft', 'posted');

-- Next receipt number per organization (no gaps: a rolled-back receipt gives it back).
CREATE TABLE goods_receipt_numbers (
    organization_id uuid   PRIMARY KEY REFERENCES organizations (id),
    last_number     bigint NOT NULL CHECK (last_number > 0)
);

CREATE TABLE goods_receipts (
    id                uuid                 PRIMARY KEY,
    organization_id   uuid                 NOT NULL REFERENCES organizations (id),
    number            bigint               NOT NULL CHECK (number > 0),
    purchase_order_id uuid                 NOT NULL,
    -- The order's receiving site, and where the goods were put.
    branch_id         uuid                 NOT NULL,
    location_id       uuid                 NOT NULL,
    -- The supplier's invoice or delivery note number (BD-36), as printed.
    supplier_document text                 NOT NULL CHECK (length(btrim(supplier_document)) BETWEEN 1 AND 100),
    received_on       date                 NOT NULL,
    notes             text                 CHECK (notes IS NULL OR length(btrim(notes)) BETWEEN 1 AND 1000),
    status            goods_receipt_status NOT NULL DEFAULT 'draft',
    posting_id        uuid,
    posted_by         uuid                 REFERENCES users (id),
    posted_at         timestamptz,
    created_by        uuid                 NOT NULL REFERENCES users (id),
    created_at        timestamptz          NOT NULL DEFAULT now(),
    updated_by        uuid                 NOT NULL REFERENCES users (id),
    updated_at        timestamptz          NOT NULL DEFAULT now(),
    version           integer              NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, purchase_order_id) REFERENCES purchase_orders (organization_id, id),
    FOREIGN KEY (organization_id, branch_id, location_id) REFERENCES locations (organization_id, branch_id, id),
    FOREIGN KEY (organization_id, branch_id, posting_id)
        REFERENCES inventory_postings (organization_id, branch_id, id),
    CONSTRAINT goods_receipts_posted CHECK (
        (status = 'posted') = (posting_id IS NOT NULL AND posted_by IS NOT NULL AND posted_at IS NOT NULL))
);

-- One supplier document per order: the same delivery note entered twice is a mistake.
CREATE UNIQUE INDEX goods_receipts_document_unique
    ON goods_receipts (organization_id, purchase_order_id, upper(btrim(supplier_document)));
CREATE INDEX goods_receipts_list_idx ON goods_receipts (organization_id, number DESC);
CREATE INDEX goods_receipts_order_idx ON goods_receipts (organization_id, purchase_order_id);

-- A posted receipt never changes; a draft keeps its order, site and number.
CREATE FUNCTION guard_goods_receipt() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'posted' THEN
        RAISE EXCEPTION 'a posted goods receipt never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.organization_id IS DISTINCT FROM OLD.organization_id
       OR NEW.number IS DISTINCT FROM OLD.number
       OR NEW.purchase_order_id IS DISTINCT FROM OLD.purchase_order_id
       OR NEW.branch_id IS DISTINCT FROM OLD.branch_id
       OR NEW.created_by IS DISTINCT FROM OLD.created_by THEN
        RAISE EXCEPTION 'a goods receipt''s number, order, site and recorder never change'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER goods_receipts_fixed BEFORE UPDATE ON goods_receipts
    FOR EACH ROW EXECUTE FUNCTION guard_goods_receipt();

CREATE TRIGGER goods_receipts_no_delete BEFORE DELETE ON goods_receipts
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- What arrived for one order line, in the order line's unit: the ordered quantity received
-- and, apart, the supplier's free goods (BD-37), of one lot as printed.
CREATE TABLE goods_receipt_lines (
    goods_receipt_id  uuid              NOT NULL,
    line_no           smallint          NOT NULL CHECK (line_no BETWEEN 1 AND 200),
    organization_id   uuid              NOT NULL,
    purchase_order_id uuid              NOT NULL,
    order_line_no     smallint          NOT NULL,
    quantity          bigint            NOT NULL CHECK (quantity >= 0),
    bonus_quantity    bigint            NOT NULL DEFAULT 0 CHECK (bonus_quantity >= 0),
    lot_number        text              NOT NULL CHECK (length(lot_number) BETWEEN 1 AND 100),
    expires_on        date              NOT NULL,
    expiry_precision  expiry_precision  NOT NULL,
    manufactured_on   date              CHECK (manufactured_on IS NULL OR manufactured_on <= expires_on),
    -- The ledger batch, set when the receipt is posted.
    batch_id          uuid,
    PRIMARY KEY (goods_receipt_id, line_no),
    CONSTRAINT goods_receipt_lines_something CHECK (quantity + bonus_quantity > 0),
    FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id),
    FOREIGN KEY (purchase_order_id, order_line_no) REFERENCES purchase_order_lines (purchase_order_id, line_no),
    FOREIGN KEY (batch_id) REFERENCES batches (id)
);

-- One line per order line and lot (lots compare as the ledger does, ignoring case).
CREATE UNIQUE INDEX goods_receipt_lines_one_per_lot
    ON goods_receipt_lines (goods_receipt_id, order_line_no, batch_lot_key(lot_number));

-- Lines change only while their receipt is a draft, and always belong to its order.
CREATE FUNCTION guard_goods_receipt_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    receipt goods_receipts%ROWTYPE;
BEGIN
    SELECT * INTO receipt FROM goods_receipts
    WHERE id = COALESCE(NEW.goods_receipt_id, OLD.goods_receipt_id);
    IF receipt.status <> 'draft' THEN
        RAISE EXCEPTION 'the lines of a posted goods receipt never change'
            USING ERRCODE = 'check_violation';
    END IF;
    IF TG_OP <> 'DELETE' AND NEW.purchase_order_id IS DISTINCT FROM receipt.purchase_order_id THEN
        RAISE EXCEPTION 'a receipt line belongs to the receipt''s purchase order'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN COALESCE(NEW, OLD);
END $$;

CREATE TRIGGER goods_receipt_lines_fixed BEFORE INSERT OR UPDATE OR DELETE ON goods_receipt_lines
    FOR EACH ROW EXECUTE FUNCTION guard_goods_receipt_line();
