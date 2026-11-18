-- Increment 2a.6: what the Postgres catalogue store needs beyond 20261118000001/2.
--
-- 1. Ingredient order. Formulation identity sorts ingredients by ID (stable duplicate key),
--    but labels print them as the pharmacist entered them ("Amoxicillin + Clavulanic acid").
--    The label is rebuilt at approval, so the order must be stored.
-- 2. Product names. Devices and other goods are named by a person, not by a formulation;
--    the name is kept so the label (brand + name) can be rebuilt at approval.
-- 3. A product's brand belongs to the product's manufacturer (2a.5 review).

-- ---------------------------------------------------------------------------
-- 1. formulation_ingredients.position
-- ---------------------------------------------------------------------------

ALTER TABLE formulation_ingredients ADD COLUMN position smallint;

-- Existing rows get ID order. The frozen-identity trigger would refuse this for submitted
-- formulations; the backfill does not change identity, only adds the missing order.
ALTER TABLE formulation_ingredients DISABLE TRIGGER formulation_ingredients_frozen;
UPDATE formulation_ingredients fi SET position = numbered.n
FROM (
    SELECT formulation_id, ingredient_id,
           row_number() OVER (PARTITION BY formulation_id ORDER BY ingredient_id) AS n
    FROM formulation_ingredients
) numbered
WHERE fi.formulation_id = numbered.formulation_id
  AND fi.ingredient_id = numbered.ingredient_id;
ALTER TABLE formulation_ingredients ENABLE TRIGGER formulation_ingredients_frozen;

-- A row written without a position goes last.
CREATE FUNCTION default_ingredient_position() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.position IS NULL THEN
        SELECT COALESCE(max(position), 0) + 1 INTO NEW.position
            FROM formulation_ingredients WHERE formulation_id = NEW.formulation_id;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER formulation_ingredients_position BEFORE INSERT ON formulation_ingredients
    FOR EACH ROW EXECUTE FUNCTION default_ingredient_position();

ALTER TABLE formulation_ingredients
    ALTER COLUMN position SET NOT NULL,
    ADD CONSTRAINT formulation_ingredients_position_range CHECK (position BETWEEN 1 AND 20),
    ADD CONSTRAINT formulation_ingredients_position_unique UNIQUE (formulation_id, position);

-- ---------------------------------------------------------------------------
-- 2. products.name
-- ---------------------------------------------------------------------------

ALTER TABLE products
    ADD COLUMN name text CHECK (name IS NULL OR length(btrim(name)) BETWEEN 1 AND 200),
    -- A medicine is named by its formulation; anything else needs a name.
    ADD CONSTRAINT products_name_by_kind CHECK ((product_kind = 'medicine') = (name IS NULL));

-- ---------------------------------------------------------------------------
-- 3. Brand and manufacturer agree
-- ---------------------------------------------------------------------------

CREATE FUNCTION raise_brand_manufacturer_mismatch() RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a product''s brand must belong to the product''s manufacturer'
        USING ERRCODE = 'check_violation', CONSTRAINT = 'products_brand_manufacturer';
END;
$$;

CREATE FUNCTION guard_product_brand() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.brand_id IS NOT NULL AND EXISTS (
            SELECT 1 FROM brands
            WHERE id = NEW.brand_id
              AND manufacturer_id IS NOT NULL
              AND manufacturer_id <> NEW.manufacturer_id) THEN
        PERFORM raise_brand_manufacturer_mismatch();
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER products_brand_manufacturer
    BEFORE INSERT OR UPDATE OF brand_id, manufacturer_id ON products
    FOR EACH ROW EXECUTE FUNCTION guard_product_brand();

-- A draft brand moved to another manufacturer must not strand its products.
CREATE FUNCTION guard_brand_products() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.manufacturer_id IS NOT NULL AND EXISTS (
            SELECT 1 FROM products
            WHERE brand_id = NEW.id AND manufacturer_id <> NEW.manufacturer_id) THEN
        PERFORM raise_brand_manufacturer_mismatch();
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER brands_products_manufacturer BEFORE UPDATE OF manufacturer_id ON brands
    FOR EACH ROW EXECUTE FUNCTION guard_brand_products();
