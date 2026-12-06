-- Branch price lists (BD-44): a branch may have its own approved price per SKU, level and
-- sale unit. A branch without one sells at the organization list price; the main warehouse
-- sells from the organization list only, so only a site of kind 'branch' gets a list.
--
-- A price change still belongs to exactly one list, so its scope is the list's: the
-- organization, or one branch.

ALTER TABLE price_lists DROP CONSTRAINT price_lists_kind_check;

ALTER TABLE price_lists
    ADD COLUMN branch_id uuid,
    ADD CONSTRAINT price_lists_kind_check CHECK (kind IN ('organization', 'branch')),
    ADD CONSTRAINT price_lists_branch CHECK ((kind = 'branch') = (branch_id IS NOT NULL)),
    ADD CONSTRAINT price_lists_branch_fk
        FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id);

CREATE UNIQUE INDEX price_lists_one_branch_list
    ON price_lists (organization_id, branch_id) WHERE kind = 'branch';

-- Only a branch, never the main warehouse, has a list of its own; and a list never changes
-- its kind or branch.
CREATE FUNCTION guard_price_list() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND (NEW.organization_id, NEW.kind, NEW.branch_id)
        IS DISTINCT FROM (OLD.organization_id, OLD.kind, OLD.branch_id) THEN
        RAISE EXCEPTION 'a price list never changes its kind or branch'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.kind = 'branch' AND NOT EXISTS (
        SELECT 1 FROM branches
        WHERE organization_id = NEW.organization_id AND id = NEW.branch_id AND kind = 'branch'
    ) THEN
        RAISE EXCEPTION 'only a branch has its own price list; the main warehouse sells from the organization list'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER price_lists_guard BEFORE INSERT OR UPDATE ON price_lists
    FOR EACH ROW EXECUTE FUNCTION guard_price_list();

-- Prices in force are read per list: the branch's own row, else the organization's.
DROP INDEX sku_prices_in_force_idx;
CREATE INDEX sku_prices_in_force_idx
    ON sku_prices (organization_id, price_list_id, sku_id, level, unit_code,
                   effective_from DESC, approved_at DESC);
CREATE INDEX sku_prices_list_level_idx
    ON sku_prices (organization_id, price_list_id, level, effective_from DESC);
