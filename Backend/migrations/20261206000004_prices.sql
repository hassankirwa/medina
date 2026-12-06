-- Pricing phase 2 (BD-04, BD-42): selling prices per SKU, level and sale unit, effective-dated,
-- changed only through a price change request approved by a second person.
--
-- Prices are VAT-exclusive KES with two decimal places. A price is in force from its effective
-- date (a calendar date, read in the branch's own timezone) until a later one for the same
-- level and unit takes over; nothing runs at midnight. Prices are never edited or deleted:
-- the rows are the history.

-- One list per organization in phase 2; branch and customer lists are new kinds later.
CREATE TABLE price_lists (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    kind            text        NOT NULL CHECK (kind IN ('organization')),
    name            text        NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id)
);

CREATE UNIQUE INDEX price_lists_one_organization_list
    ON price_lists (organization_id) WHERE kind = 'organization';

CREATE TYPE price_level AS ENUM ('wholesale', 'retail');
CREATE TYPE price_change_status AS ENUM ('draft', 'submitted', 'approved', 'rejected', 'withdrawn');

CREATE TABLE price_change_numbers (
    organization_id uuid    PRIMARY KEY REFERENCES organizations (id),
    last_number     integer NOT NULL CHECK (last_number > 0)
);

CREATE TABLE price_changes (
    id                       uuid                PRIMARY KEY,
    organization_id          uuid                NOT NULL REFERENCES organizations (id),
    number                   integer             NOT NULL CHECK (number > 0),
    price_list_id            uuid                NOT NULL,
    sku_id                   uuid                NOT NULL,
    status                   price_change_status NOT NULL DEFAULT 'draft',
    effective_from           date                NOT NULL,
    -- Why the prices change (required).
    reason                   text                NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 1000),
    created_by               uuid                NOT NULL REFERENCES users (id),
    created_at               timestamptz         NOT NULL DEFAULT now(),
    updated_by               uuid                NOT NULL REFERENCES users (id),
    updated_at               timestamptz         NOT NULL DEFAULT now(),
    submitted_by             uuid                REFERENCES users (id),
    submitted_at             timestamptz,
    -- Who approved, rejected or withdrew it, when, and their comment.
    decided_by               uuid                REFERENCES users (id),
    decided_at               timestamptz,
    decision_comment         text                CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    -- Approval evidence: the pricing setting version and the weighted-average cost per base
    -- unit the prices were checked against, and whether the approver overrode the minimum.
    settings_proposal_id     uuid,
    average_cost_at_decision numeric(20,6)       CHECK (average_cost_at_decision IS NULL OR average_cost_at_decision >= 0),
    below_minimum_overridden boolean             NOT NULL DEFAULT false,
    version                  integer             NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, price_list_id) REFERENCES price_lists (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, settings_proposal_id) REFERENCES setting_proposals (organization_id, id),
    CONSTRAINT price_changes_submitted CHECK (
        status NOT IN ('submitted', 'approved', 'rejected')
        OR (submitted_by IS NOT NULL AND submitted_at IS NOT NULL)),
    CONSTRAINT price_changes_decided CHECK (
        (status IN ('approved', 'rejected', 'withdrawn')) = (decided_by IS NOT NULL AND decided_at IS NOT NULL)),
    CONSTRAINT price_changes_approval_evidence CHECK (
        (status = 'approved') = (settings_proposal_id IS NOT NULL)),
    CONSTRAINT price_changes_rejection_comment CHECK (status <> 'rejected' OR decision_comment IS NOT NULL),
    -- An override is always explained.
    CONSTRAINT price_changes_override_comment CHECK (
        NOT below_minimum_overridden OR (status = 'approved' AND decision_comment IS NOT NULL)),
    -- Four eyes, also held here: the drafter and the submitter never decide it.
    CONSTRAINT price_changes_four_eyes CHECK (
        status NOT IN ('approved', 'rejected')
        OR (decided_by <> created_by AND decided_by <> submitted_by))
);

CREATE INDEX price_changes_sku_idx ON price_changes (organization_id, sku_id, number DESC);
CREATE INDEX price_changes_status_idx ON price_changes (organization_id, status, number DESC);

CREATE TABLE price_change_lines (
    price_change_id uuid          NOT NULL,
    organization_id uuid          NOT NULL,
    line_no         integer       NOT NULL CHECK (line_no BETWEEN 1 AND 20),
    level           price_level   NOT NULL,
    unit_code       text          NOT NULL,
    -- The approved sale unit version priced, and its base units, as proposed.
    sku_uom_id      uuid          NOT NULL,
    base_quantity   bigint        NOT NULL CHECK (base_quantity > 0),
    -- As typed, and as rounded by the pricing setting (what takes effect).
    requested_price numeric(14,2) NOT NULL CHECK (requested_price > 0),
    price           numeric(14,2) NOT NULL CHECK (price > 0),
    -- Set at approval: cost × (1 + minimum markup) up to the cent (null without a cost), and
    -- whether the price was under it (null when it could not be checked).
    minimum_price   numeric(14,2),
    below_minimum   boolean,
    PRIMARY KEY (price_change_id, line_no),
    UNIQUE (price_change_id, level, unit_code),
    FOREIGN KEY (organization_id, price_change_id) REFERENCES price_changes (organization_id, id),
    FOREIGN KEY (organization_id, sku_uom_id) REFERENCES sku_uoms (organization_id, id)
);

-- A decided or withdrawn change never changes; a pending one keeps its number, list, SKU and
-- drafter, and its date, reason and lines change only while it is a draft.
CREATE FUNCTION guard_price_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status NOT IN ('draft', 'submitted') THEN
        RAISE EXCEPTION 'a decided price change never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.number, NEW.price_list_id, NEW.sku_id, NEW.created_by, NEW.created_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.number, OLD.price_list_id, OLD.sku_id, OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'a price change''s number, list, SKU and drafter never change'
            USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status <> 'draft'
       AND (NEW.effective_from, NEW.reason) IS DISTINCT FROM (OLD.effective_from, OLD.reason) THEN
        RAISE EXCEPTION 'a submitted price change is frozen' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER price_changes_guard BEFORE UPDATE ON price_changes
    FOR EACH ROW EXECUTE FUNCTION guard_price_change();
CREATE TRIGGER price_changes_no_delete BEFORE DELETE ON price_changes
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER price_changes_no_truncate BEFORE TRUNCATE ON price_changes
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- Lines are written while their change is a draft; while it is submitted only the approval
-- evidence is set (by the approval, just before the status moves).
CREATE FUNCTION guard_price_change_line() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent price_change_status;
BEGIN
    SELECT status INTO parent FROM price_changes
    WHERE id = COALESCE(NEW.price_change_id, OLD.price_change_id);
    IF parent = 'draft' THEN
        RETURN COALESCE(NEW, OLD);
    END IF;
    IF parent = 'submitted' AND TG_OP = 'UPDATE'
       AND (NEW.price_change_id, NEW.organization_id, NEW.line_no, NEW.level, NEW.unit_code,
            NEW.sku_uom_id, NEW.base_quantity, NEW.requested_price, NEW.price)
           IS NOT DISTINCT FROM
           (OLD.price_change_id, OLD.organization_id, OLD.line_no, OLD.level, OLD.unit_code,
            OLD.sku_uom_id, OLD.base_quantity, OLD.requested_price, OLD.price) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'the lines of a price change are frozen once it is submitted'
        USING ERRCODE = 'check_violation';
END $$;

CREATE TRIGGER price_change_lines_guard BEFORE INSERT OR UPDATE OR DELETE ON price_change_lines
    FOR EACH ROW EXECUTE FUNCTION guard_price_change_line();
CREATE TRIGGER price_change_lines_no_truncate BEFORE TRUNCATE ON price_change_lines
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- The prices themselves: one row per approved line, never changed. In force on day D at a
-- branch: the row with the latest effective_from <= D (D = the branch's local date), the
-- later approval winning on the same date.
CREATE TABLE sku_prices (
    id              uuid          PRIMARY KEY,
    organization_id uuid          NOT NULL,
    price_list_id   uuid          NOT NULL,
    sku_id          uuid          NOT NULL,
    level           price_level   NOT NULL,
    unit_code       text          NOT NULL,
    base_quantity   bigint        NOT NULL CHECK (base_quantity > 0),
    price           numeric(14,2) NOT NULL CHECK (price > 0),
    effective_from  date          NOT NULL,
    price_change_id uuid          NOT NULL,
    line_no         integer       NOT NULL,
    approved_by     uuid          NOT NULL REFERENCES users (id),
    approved_at     timestamptz   NOT NULL,
    UNIQUE (price_change_id, line_no),
    FOREIGN KEY (organization_id, price_list_id) REFERENCES price_lists (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, price_change_id) REFERENCES price_changes (organization_id, id),
    FOREIGN KEY (organization_id, unit_code) REFERENCES inventory_units (organization_id, code)
);

CREATE INDEX sku_prices_in_force_idx
    ON sku_prices (organization_id, sku_id, level, unit_code, effective_from DESC, approved_at DESC);

CREATE TRIGGER sku_prices_append_only BEFORE UPDATE OR DELETE ON sku_prices
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER sku_prices_no_truncate BEFORE TRUNCATE ON sku_prices
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
