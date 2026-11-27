-- Increment 7.4 (ADR 0013 §4): quality release and hold of received stock.
--
-- Each decision takes part of one posted receipt line out of quarantine through one ledger
-- bucket move: released to `available`, or held as `damaged` or `expired` with a reason.
-- Released plus held never exceeds what the line put into quarantine, and the person who
-- posted the receipt never decides on it.

CREATE TYPE quality_outcome AS ENUM ('release', 'hold');

CREATE TABLE quality_decisions (
    id                uuid            PRIMARY KEY,
    organization_id   uuid            NOT NULL,
    branch_id         uuid            NOT NULL,
    goods_receipt_id  uuid            NOT NULL,
    receipt_line_no   smallint        NOT NULL,
    outcome           quality_outcome NOT NULL,
    -- Where the stock went: `available` when released; `damaged` or `expired` when held.
    bucket            stock_bucket    NOT NULL,
    -- As entered, in `unit_code`, and the same in base units.
    quantity          bigint          NOT NULL CHECK (quantity > 0),
    unit_code         text            NOT NULL,
    base_quantity     bigint          NOT NULL CHECK (base_quantity > 0),
    reason            text            CHECK (reason IS NULL OR length(btrim(reason)) BETWEEN 1 AND 500),
    posting_id        uuid            NOT NULL UNIQUE,
    decided_by        uuid            NOT NULL REFERENCES users (id),
    decided_at        timestamptz     NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id),
    FOREIGN KEY (goods_receipt_id, receipt_line_no) REFERENCES goods_receipt_lines (goods_receipt_id, line_no),
    FOREIGN KEY (organization_id, branch_id, posting_id)
        REFERENCES inventory_postings (organization_id, branch_id, id),
    CONSTRAINT quality_decisions_bucket CHECK (
        (outcome = 'release' AND bucket = 'available')
        OR (outcome = 'hold' AND bucket IN ('damaged', 'expired'))),
    CONSTRAINT quality_decisions_hold_reason CHECK (outcome = 'release' OR reason IS NOT NULL)
);

CREATE INDEX quality_decisions_receipt_idx
    ON quality_decisions (organization_id, goods_receipt_id, receipt_line_no);

-- Checked as each decision is written, under a lock on its receipt line, so decisions on one
-- line are taken one at a time.
CREATE FUNCTION guard_quality_decision() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    receipt  goods_receipts%ROWTYPE;
    line     goods_receipt_lines%ROWTYPE;
    received bigint;
    decided  bigint;
BEGIN
    SELECT * INTO line FROM goods_receipt_lines
    WHERE goods_receipt_id = NEW.goods_receipt_id AND line_no = NEW.receipt_line_no
    FOR UPDATE;
    SELECT * INTO receipt FROM goods_receipts WHERE id = NEW.goods_receipt_id;
    IF receipt.status IS DISTINCT FROM 'posted' THEN
        RAISE EXCEPTION 'only a posted goods receipt is released or held'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.branch_id IS DISTINCT FROM receipt.branch_id THEN
        RAISE EXCEPTION 'a quality decision is made at the receipt''s site'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.decided_by = receipt.posted_by THEN
        RAISE EXCEPTION 'the person who posted a receipt does not release or hold it'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NOT EXISTS (
            SELECT 1 FROM inventory_postings
            WHERE id = NEW.posting_id AND kind = 'bucket_move'
              AND source_type = 'quality_decision' AND source_id = NEW.id) THEN
        RAISE EXCEPTION 'a quality decision is posted as its own bucket move'
            USING ERRCODE = 'check_violation';
    END IF;
    SELECT quantity INTO received FROM inventory_entries
    WHERE posting_id = receipt.posting_id AND batch_id = line.batch_id
      AND location_id = receipt.location_id AND bucket = 'quarantine';
    SELECT coalesce(sum(base_quantity), 0) INTO decided FROM quality_decisions
    WHERE goods_receipt_id = NEW.goods_receipt_id AND receipt_line_no = NEW.receipt_line_no;
    IF decided + NEW.base_quantity > coalesce(received, 0) THEN
        RAISE EXCEPTION 'released and held never exceed what the receipt line put into quarantine'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER quality_decisions_guard BEFORE INSERT ON quality_decisions
    FOR EACH ROW EXECUTE FUNCTION guard_quality_decision();

-- Decisions are history: corrected by a new posting, never changed or deleted.
CREATE TRIGGER quality_decisions_append_only BEFORE UPDATE OR DELETE ON quality_decisions
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
