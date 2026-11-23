-- Increment 2d.R1 (ADR 0011). Earlier migrations are committed, so they are not edited.
--
-- 1. A product may have no manufacturer yet ("unverified"): the client's product list has
--    none, and none may be invented. Such a product keeps its source wording, which stands
--    in for manufacturer and brand in the duplicate key.
-- 2. A brand with a known owner settles the manufacturer: an unverified product may only use
--    a brand without one. The old guard compared with `<>`, which is never true against NULL.

ALTER TABLE products ALTER COLUMN manufacturer_id DROP NOT NULL;

ALTER TABLE products ADD CONSTRAINT products_unverified_keeps_source
    CHECK (manufacturer_id IS NOT NULL OR original_label IS NOT NULL);

CREATE OR REPLACE FUNCTION guard_product_brand() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.brand_id IS NOT NULL AND EXISTS (
            SELECT 1 FROM brands
            WHERE id = NEW.brand_id
              AND manufacturer_id IS NOT NULL
              AND manufacturer_id IS DISTINCT FROM NEW.manufacturer_id) THEN
        PERFORM raise_brand_manufacturer_mismatch();
    END IF;
    RETURN NEW;
END;
$$;

-- The same for a draft brand given an owner later: its unverified products would be stranded.
CREATE OR REPLACE FUNCTION guard_brand_products() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.manufacturer_id IS NOT NULL AND EXISTS (
            SELECT 1 FROM products
            WHERE brand_id = NEW.id AND manufacturer_id IS DISTINCT FROM NEW.manufacturer_id) THEN
        PERFORM raise_brand_manufacturer_mismatch();
    END IF;
    RETURN NEW;
END;
$$;

-- 3. Approval needs an approved manufacturer only when there is one: an unverified product
--    may be approved (ADR 0011). The 2a guard read NULL as "not approved".
CREATE OR REPLACE FUNCTION guard_product_parents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.formulation_id IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM formulations WHERE id = NEW.formulation_id AND status = 'approved') THEN
        PERFORM raise_parent_unapproved('product', 'formulation');
    END IF;
    IF NEW.manufacturer_id IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM manufacturers WHERE id = NEW.manufacturer_id AND status = 'approved') THEN
        PERFORM raise_parent_unapproved('product', 'manufacturer');
    END IF;
    IF NEW.brand_id IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM brands WHERE id = NEW.brand_id AND status = 'approved') THEN
        PERFORM raise_parent_unapproved('product', 'brand');
    END IF;
    RETURN NEW;
END;
$$;
