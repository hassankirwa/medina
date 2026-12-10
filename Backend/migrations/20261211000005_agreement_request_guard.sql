-- Review fix (2026-12-08): the agreement overlap guard ran only when an agreement's list was
-- inserted. A request made later (an amendment, or a new first request on an agreement whose
-- first one was rejected) could revive an agreement that now overlaps a newer one, and two
-- amendments made at the same moment could both stay open.
--
-- Every request made on an agreement, and every one submitted or approved, takes the same
-- per-customer, per-site lock as the agreement insert, then refuses a second open request on
-- the agreement and an overlap with another live agreement of that customer at that site.
-- The application checks the same under the same lock first and answers with 409s; this
-- trigger is the database's own guarantee.

CREATE FUNCTION guard_agreement_request() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    list price_lists%ROWTYPE;
BEGIN
    IF TG_OP = 'UPDATE' AND (NEW.status = OLD.status OR NEW.status NOT IN ('submitted', 'approved')) THEN
        RETURN NEW;
    END IF;
    SELECT * INTO list FROM price_lists WHERE id = NEW.price_list_id;
    IF list.kind <> 'customer' THEN
        RETURN NEW;
    END IF;
    PERFORM pg_advisory_xact_lock(
        hashtextextended(list.customer_id::text || '/' || list.selling_branch_id::text, 0));
    IF NEW.status IN ('draft', 'submitted') AND EXISTS (
        SELECT 1 FROM price_changes
        WHERE price_list_id = NEW.price_list_id AND id <> NEW.id
          AND status IN ('draft', 'submitted')
    ) THEN
        RAISE EXCEPTION 'an agreement has one request open at a time'
            USING ERRCODE = 'exclusion_violation';
    END IF;
    IF EXISTS (
        SELECT 1 FROM price_lists o
        WHERE o.organization_id = list.organization_id AND o.kind = 'customer'
          AND o.id <> list.id AND o.customer_id = list.customer_id
          AND o.selling_branch_id = list.selling_branch_id
          AND o.valid_from <= list.valid_to AND list.valid_from <= o.valid_to
          AND (EXISTS (SELECT 1 FROM sku_prices p WHERE p.price_list_id = o.id)
               OR EXISTS (SELECT 1 FROM price_changes c
                          WHERE c.price_list_id = o.id AND c.status IN ('draft', 'submitted')))
    ) THEN
        RAISE EXCEPTION 'the customer already has an agreement at this site for part of that period'
            USING ERRCODE = 'exclusion_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER price_changes_agreement_guard
    BEFORE INSERT OR UPDATE OF status ON price_changes
    FOR EACH ROW EXECUTE FUNCTION guard_agreement_request();
