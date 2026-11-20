-- Increment 2b.3 review. Earlier migrations are committed, so they are not edited.
--
-- 1. Approval guards raised a check violation with no constraint name, so the store could not
--    tell "a parent is not approved" from a real failure: an approval that lost a race with a
--    parent's change answered 500. The guard now names `catalogue_parent_approved`, which
--    the store answers with 409 INCOMPLETE_RECORD (2a and 2b approvals alike).
-- 2. A barcode could be approved on a deactivated SKU: only its unit was checked, and a
--    unit stays approved when its SKU is retired. Units and aliases already need approved
--    parents; barcodes now need an approved SKU too.
-- 3. Barcode approval that waited on its unit version (FOR SHARE, 20261120000002) failed
--    when that version was superseded meanwhile: the re-checked row is no longer approved,
--    and the replacement, committed with it, is outside the statement's snapshot. The guard
--    looks once more with a new statement, which sees the replacement.

CREATE OR REPLACE FUNCTION raise_parent_unapproved(entity text, parent text) RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'cannot approve a % whose % is not approved', entity, parent
        USING ERRCODE = 'check_violation', CONSTRAINT = 'catalogue_parent_approved';
END;
$$;

CREATE OR REPLACE FUNCTION guard_packaging_parents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_TABLE_NAME = 'sku_uoms' THEN
        IF NOT EXISTS (SELECT 1 FROM skus WHERE id = NEW.sku_id AND status = 'approved') THEN
            PERFORM raise_parent_unapproved('sku unit', 'sku');
        END IF;
    ELSIF TG_TABLE_NAME = 'barcodes' THEN
        IF NOT EXISTS (SELECT 1 FROM skus WHERE id = NEW.sku_id AND status = 'approved') THEN
            PERFORM raise_parent_unapproved('barcode', 'sku');
        END IF;
        -- FOR SHARE: a retirement of this row waits until the barcode commits, then its
        -- commit-time check (sku_uoms_keep_barcoded_units) sees the barcode.
        PERFORM 1 FROM sku_uoms
            WHERE sku_id = NEW.sku_id AND unit_code = NEW.unit_code AND status = 'approved'
            FOR SHARE;
        IF NOT FOUND THEN
            -- The version waited on may have been replaced; a new statement sees the
            -- replacement committed with the retirement.
            PERFORM 1 FROM sku_uoms
                WHERE sku_id = NEW.sku_id AND unit_code = NEW.unit_code AND status = 'approved'
                FOR SHARE;
            IF NOT FOUND THEN
                PERFORM raise_parent_unapproved('barcode', 'sku unit');
            END IF;
        END IF;
    ELSIF TG_TABLE_NAME = 'aliases' THEN
        IF NOT EXISTS (
                SELECT 1 FROM ingredients WHERE id = NEW.ingredient_id AND status = 'approved'
                UNION ALL
                SELECT 1 FROM brands WHERE id = NEW.brand_id AND status = 'approved'
                UNION ALL
                SELECT 1 FROM products WHERE id = NEW.product_id AND status = 'approved'
                UNION ALL
                SELECT 1 FROM skus WHERE id = NEW.sku_id AND status = 'approved') THEN
            PERFORM raise_parent_unapproved('alias', NEW.owner_type::text);
        END IF;
    END IF;
    RETURN NEW;
END;
$$;
