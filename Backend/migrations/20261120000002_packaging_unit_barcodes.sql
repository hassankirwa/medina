-- Increment 2b.2 review of catalogue_packaging (20261120000001, already committed, so not
-- edited).
--
-- An approved barcode could be left on a unit with no approved version: deactivating the
-- unit was not checked, and approving a barcode read the unit without a lock, so a
-- concurrent deactivation slipped past. A scan would then find a SKU and a unit with no
-- conversion.
--
-- 1. Barcode approval locks the unit version it relies on (FOR SHARE), so a concurrent
--    deactivation waits for it and then sees the barcode.
-- 2. A unit version leaving `approved` must leave an approved version behind for any
--    approved barcode on that unit. Checked at commit, so replacing a version (deactivate
--    the old, approve the new) works in one transaction.

-- ---------------------------------------------------------------------------
-- 1. Barcode approval locks its unit version
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION guard_packaging_parents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_TABLE_NAME = 'sku_uoms' THEN
        IF NOT EXISTS (SELECT 1 FROM skus WHERE id = NEW.sku_id AND status = 'approved') THEN
            PERFORM raise_parent_unapproved('sku unit', 'sku');
        END IF;
    ELSIF TG_TABLE_NAME = 'barcodes' THEN
        -- FOR SHARE: a deactivation of this row waits until the barcode commits, then its
        -- commit-time check (below) sees the barcode. If the deactivation came first, the
        -- locked row is re-read as inactive and no longer matches.
        PERFORM 1 FROM sku_uoms
            WHERE sku_id = NEW.sku_id AND unit_code = NEW.unit_code AND status = 'approved'
            FOR SHARE;
        IF NOT FOUND THEN
            PERFORM raise_parent_unapproved('barcode', 'sku unit');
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

-- ---------------------------------------------------------------------------
-- 2. Approved barcodes keep an approved unit version
-- ---------------------------------------------------------------------------

CREATE FUNCTION guard_unit_keeps_its_barcodes() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM barcodes
               WHERE sku_id = NEW.sku_id AND unit_code = NEW.unit_code AND status = 'approved')
       AND NOT EXISTS (SELECT 1 FROM sku_uoms
                       WHERE sku_id = NEW.sku_id AND unit_code = NEW.unit_code
                         AND status = 'approved') THEN
        RAISE EXCEPTION 'unit % still has approved barcodes: replace its version or deactivate them first',
            NEW.unit_code
            USING ERRCODE = 'check_violation', CONSTRAINT = 'sku_uoms_keep_barcoded_units';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER sku_uoms_keep_barcoded_units
    AFTER UPDATE OF status ON sku_uoms
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW WHEN (OLD.status = 'approved' AND NEW.status <> 'approved')
    EXECUTE FUNCTION guard_unit_keeps_its_barcodes();
