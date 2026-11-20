-- Increment 2a review of catalogue_core (20261118000001, already committed, so not edited).
--
-- 1. Status could move backwards by plain UPDATE (approved → draft), which unfroze identity
--    for the next statement. Status now moves only along the review lifecycle, and every
--    record starts as a draft.
-- 2. Adding an ingredient row raced with submitting its formulation: the guard read the
--    parent's status without a lock. It now locks the parent row (FOR SHARE), so it waits for
--    a concurrent submit and then sees the new status.
-- 3. Review history rows were not checked to describe a real transition.
-- 4. Indexes for the composite foreign keys that had none.

-- ---------------------------------------------------------------------------
-- 1. Lifecycle transitions (same table as catalogue::lifecycle::CatalogueStatus::apply)
-- ---------------------------------------------------------------------------

CREATE FUNCTION catalogue_transition_allowed(from_status catalogue_status, to_status catalogue_status)
RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
    SELECT (from_status = 'draft' AND to_status = 'in_review')
        OR (from_status = 'in_review' AND to_status IN ('approved', 'draft'))
        OR (from_status = 'approved' AND to_status = 'inactive');
$$;

CREATE FUNCTION guard_status_transition() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        IF NEW.status <> 'draft' THEN
            RAISE EXCEPTION 'a new % must start as a draft', TG_TABLE_NAME
                USING ERRCODE = 'check_violation';
        END IF;
    ELSIF NEW.status IS DISTINCT FROM OLD.status
            AND NOT catalogue_transition_allowed(OLD.status, NEW.status) THEN
        RAISE EXCEPTION '% cannot move from % to %', TG_TABLE_NAME, OLD.status, NEW.status
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER ingredients_status_transition BEFORE INSERT OR UPDATE OF status ON ingredients
    FOR EACH ROW EXECUTE FUNCTION guard_status_transition();
CREATE TRIGGER manufacturers_status_transition BEFORE INSERT OR UPDATE OF status ON manufacturers
    FOR EACH ROW EXECUTE FUNCTION guard_status_transition();
CREATE TRIGGER brands_status_transition BEFORE INSERT OR UPDATE OF status ON brands
    FOR EACH ROW EXECUTE FUNCTION guard_status_transition();
CREATE TRIGGER formulations_status_transition BEFORE INSERT OR UPDATE OF status ON formulations
    FOR EACH ROW EXECUTE FUNCTION guard_status_transition();
CREATE TRIGGER products_status_transition BEFORE INSERT OR UPDATE OF status ON products
    FOR EACH ROW EXECUTE FUNCTION guard_status_transition();
CREATE TRIGGER skus_status_transition BEFORE INSERT OR UPDATE OF status ON skus
    FOR EACH ROW EXECUTE FUNCTION guard_status_transition();

-- ---------------------------------------------------------------------------
-- 2. Ingredient rows lock their formulation while checking it is a draft
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION guard_formulation_ingredients() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent_status catalogue_status;
BEGIN
    -- FOR SHARE blocks behind a concurrent submit (which updates the row) and then reads the
    -- committed status, so a row cannot slip into a formulation that just left draft.
    SELECT status INTO parent_status FROM formulations
        WHERE id = COALESCE(NEW.formulation_id, OLD.formulation_id)
        FOR SHARE;
    IF parent_status IS DISTINCT FROM 'draft' THEN
        PERFORM raise_identity_frozen('formulation');
    END IF;
    RETURN COALESCE(NEW, OLD);
END;
$$;

-- ---------------------------------------------------------------------------
-- 3. Review rows describe real transitions
-- ---------------------------------------------------------------------------

ALTER TABLE catalogue_reviews ADD CONSTRAINT catalogue_reviews_real_transition CHECK (
       (action = 'submit'     AND from_status = 'draft'     AND to_status = 'in_review')
    OR (action = 'approve'    AND from_status = 'in_review' AND to_status = 'approved')
    OR (action = 'reject'     AND from_status = 'in_review' AND to_status = 'draft')
    OR (action = 'deactivate' AND from_status = 'approved'  AND to_status = 'inactive')
);

-- ---------------------------------------------------------------------------
-- 4. Foreign-key indexes
-- ---------------------------------------------------------------------------

CREATE INDEX brands_manufacturer_idx ON brands (organization_id, manufacturer_id);
CREATE INDEX products_manufacturer_idx ON products (organization_id, manufacturer_id);
CREATE INDEX products_brand_idx ON products (organization_id, brand_id);
