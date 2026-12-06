-- Pricing phase 2 (BD-07): moving weighted-average landed cost per SKU base unit, one cost
-- pool per organization.
--
-- Moved only by posting a goods receipt and by reversing one, in that posting's own
-- transaction, under a row lock on the SKU's cost so receipts of one SKU at any site take
-- their turn. Every change keeps a history row with the stock it was averaged over.

CREATE TABLE sku_costs (
    organization_id       uuid          NOT NULL,
    sku_id                uuid          NOT NULL,
    -- Per base unit, 6 decimal places. Null only inside the first receipt's transaction.
    average_cost          numeric(20,6) CHECK (average_cost IS NULL OR average_cost >= 0),
    -- The latest receipt still standing: its cost per base unit, a reference for price
    -- reviews, never the valuation.
    last_receipt_cost     numeric(20,6) CHECK (last_receipt_cost IS NULL OR last_receipt_cost >= 0),
    last_goods_receipt_id uuid,
    last_received_on      date,
    version               integer       NOT NULL DEFAULT 0 CHECK (version >= 0),
    updated_at            timestamptz   NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, sku_id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, last_goods_receipt_id) REFERENCES goods_receipts (organization_id, id),
    CONSTRAINT sku_costs_last_receipt CHECK (
        (last_goods_receipt_id IS NULL) = (last_receipt_cost IS NULL)
        AND (last_goods_receipt_id IS NULL) = (last_received_on IS NULL))
);

CREATE TRIGGER sku_costs_no_delete
    BEFORE DELETE ON sku_costs
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TYPE cost_change_kind AS ENUM ('receipt', 'receipt_reversal');

CREATE TABLE sku_cost_changes (
    id               uuid             PRIMARY KEY,
    organization_id  uuid             NOT NULL,
    sku_id           uuid             NOT NULL,
    kind             cost_change_kind NOT NULL,
    goods_receipt_id uuid             NOT NULL,
    -- The receipt's posting, or the reversal's.
    posting_id       uuid             NOT NULL,
    -- The organization's stock of the SKU, every bucket and site, just before this change.
    on_hand_before   bigint           NOT NULL,
    -- Base units in (receipt) or out (reversal, negative).
    quantity         bigint           NOT NULL CHECK (quantity <> 0),
    -- Landed value in or out, signed like quantity.
    value            numeric(24,6)    NOT NULL,
    -- |value| / |quantity|: the receipt's cost per base unit, or what the reversal took out.
    unit_cost        numeric(20,6)    NOT NULL CHECK (unit_cost >= 0),
    average_before   numeric(20,6),
    average_after    numeric(20,6)    NOT NULL CHECK (average_after >= 0),
    changed_by       uuid             NOT NULL REFERENCES users (id),
    changed_at       timestamptz      NOT NULL DEFAULT now(),
    UNIQUE (posting_id, sku_id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts (organization_id, id),
    FOREIGN KEY (organization_id, posting_id) REFERENCES inventory_postings (organization_id, id),
    CONSTRAINT sku_cost_changes_sign CHECK (
        (kind = 'receipt') = (quantity > 0)
        AND ((quantity > 0 AND value >= 0) OR (quantity < 0 AND value <= 0)))
);

-- A receipt is costed once and reversed at most once per SKU.
CREATE UNIQUE INDEX sku_cost_changes_once
    ON sku_cost_changes (organization_id, goods_receipt_id, sku_id, kind);
CREATE INDEX sku_cost_changes_sku_idx
    ON sku_cost_changes (organization_id, sku_id, id DESC);

CREATE TRIGGER sku_cost_changes_append_only
    BEFORE UPDATE OR DELETE ON sku_cost_changes
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TRIGGER sku_cost_changes_no_truncate
    BEFORE TRUNCATE ON sku_cost_changes
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
