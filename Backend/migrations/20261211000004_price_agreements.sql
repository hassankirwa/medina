-- Customer price agreements (plan `sales-customers` phase 3; BD-47, BD-52).
--
-- An agreement (AG-0001) is a price list of kind `customer`: one customer, one selling site,
-- a period. Its prices are set only through price change requests on that list (draft →
-- submitted → approved by a second person), so the minimum check, override with a reason,
-- four eyes and audit are the ones already built.
--
-- The selling site is `selling_branch_id`, not `branch_id`: `branch_id` keeps meaning "the
-- branch's own list" for every existing reader, so an agreement is never mistaken for a
-- branch list. Any site may sell under an agreement, the main warehouse included.
--
-- What customer C pays at site B on day D for a SKU and unit: C's agreement price at B, when
-- the agreement's period covers D (its latest approved row effective on or before D); else
-- B's own list at C's price level; else the organization list at that level. Agreement
-- prices apply whatever the customer's level: a line records the customer's level when it
-- was proposed, for the record only.

ALTER TABLE price_lists DROP CONSTRAINT price_lists_kind_check;

ALTER TABLE price_lists
    ADD COLUMN customer_id       uuid,
    ADD COLUMN selling_branch_id uuid,
    ADD COLUMN agreement_number  integer CHECK (agreement_number IS NULL OR agreement_number > 0),
    ADD COLUMN valid_from        date,
    ADD COLUMN valid_to          date,
    ADD COLUMN created_by        uuid REFERENCES users (id),
    ADD CONSTRAINT price_lists_kind_check CHECK (kind IN ('organization', 'branch', 'customer')),
    ADD CONSTRAINT price_lists_customer CHECK (
        (kind = 'customer') = (customer_id IS NOT NULL AND selling_branch_id IS NOT NULL
                               AND agreement_number IS NOT NULL AND valid_from IS NOT NULL
                               AND valid_to IS NOT NULL AND created_by IS NOT NULL)),
    ADD CONSTRAINT price_lists_customer_fields CHECK (
        kind = 'customer'
        OR (customer_id IS NULL AND selling_branch_id IS NULL AND agreement_number IS NULL
            AND valid_from IS NULL AND valid_to IS NULL)),
    ADD CONSTRAINT price_lists_period CHECK (valid_from IS NULL OR valid_from <= valid_to),
    ADD CONSTRAINT price_lists_customer_fk
        FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    ADD CONSTRAINT price_lists_selling_branch_fk
        FOREIGN KEY (organization_id, selling_branch_id) REFERENCES branches (organization_id, id);

CREATE UNIQUE INDEX price_lists_agreement_number
    ON price_lists (organization_id, agreement_number) WHERE kind = 'customer';
CREATE INDEX price_lists_customer_idx
    ON price_lists (organization_id, customer_id, selling_branch_id, valid_from)
    WHERE kind = 'customer';

CREATE TABLE price_agreement_numbers (
    organization_id uuid    PRIMARY KEY REFERENCES organizations (id),
    last_number     integer NOT NULL CHECK (last_number > 0)
);

-- A customer's price at a site reads every list's rows of one SKU.
CREATE INDEX sku_prices_sku_day_idx
    ON sku_prices (organization_id, sku_id, effective_from DESC);

-- A list never changes what it is; only a branch (never the main warehouse) has its own
-- list; an agreement keeps its customer, site, number and period, and never overlaps
-- another live one (with prices, or a request still open) of the same customer at the same
-- site. The insert of an agreement and its first request share one transaction.
CREATE OR REPLACE FUNCTION guard_price_list() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND (NEW.organization_id, NEW.kind, NEW.branch_id, NEW.customer_id,
                             NEW.selling_branch_id, NEW.agreement_number, NEW.valid_from,
                             NEW.valid_to, NEW.created_by)
        IS DISTINCT FROM (OLD.organization_id, OLD.kind, OLD.branch_id, OLD.customer_id,
                          OLD.selling_branch_id, OLD.agreement_number, OLD.valid_from,
                          OLD.valid_to, OLD.created_by) THEN
        RAISE EXCEPTION 'a price list never changes its kind, branch, customer or period'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.kind = 'branch' AND NOT EXISTS (
        SELECT 1 FROM branches
        WHERE organization_id = NEW.organization_id AND id = NEW.branch_id AND kind = 'branch'
    ) THEN
        RAISE EXCEPTION 'only a branch has its own price list; the main warehouse sells from the organization list'
            USING ERRCODE = 'check_violation';
    END IF;
    IF TG_OP = 'INSERT' AND NEW.kind = 'customer' THEN
        -- Serializes agreements of one customer at one site, then refuses an overlap.
        PERFORM pg_advisory_xact_lock(
            hashtextextended(NEW.customer_id::text || '/' || NEW.selling_branch_id::text, 0));
        IF EXISTS (
            SELECT 1 FROM price_lists
            WHERE organization_id = NEW.organization_id AND kind = 'customer'
              AND customer_id = NEW.customer_id AND selling_branch_id = NEW.selling_branch_id
              AND valid_from <= NEW.valid_to AND NEW.valid_from <= valid_to
              -- An agreement whose every request was rejected or withdrawn holds no period.
              AND (EXISTS (SELECT 1 FROM sku_prices p WHERE p.price_list_id = price_lists.id)
                   OR EXISTS (SELECT 1 FROM price_changes c
                              WHERE c.price_list_id = price_lists.id
                                AND c.status IN ('draft', 'submitted')))
        ) THEN
            RAISE EXCEPTION 'the customer already has an agreement at this site for part of that period'
                USING ERRCODE = 'exclusion_violation';
        END IF;
    END IF;
    RETURN NEW;
END $$;
