-- Increment 2b: packaging (ADR 0010).
-- The units an organization counts and trades in, each SKU's units as exact factors to its
-- base unit, barcodes and aliases. Unit versions, barcodes and aliases are reviewed records
-- with 2a's lifecycle and four-eyes columns. As in 2a, the application enforces the rules
-- first; these guards keep them true for every writer.
--
-- Review rows for the three new record kinds need new `catalogue_entity` values; those come
-- with the domain enum in 2b.3 (a test keeps the two equal).

-- ---------------------------------------------------------------------------
-- Vocabularies (must match medina_domain::catalogue::packaging; a test enforces equality)
-- ---------------------------------------------------------------------------

CREATE TYPE barcode_symbology AS ENUM ('gtin8', 'gtin12', 'gtin13', 'gtin14', 'internal');
CREATE TYPE alias_owner AS ENUM ('ingredient', 'brand', 'product', 'sku');
CREATE TYPE alias_source AS ENUM ('staff', 'legacy_import', 'supplier');

-- ---------------------------------------------------------------------------
-- 1. inventory_units: an organization's list, seeded (ADR 0010 §2)
-- ---------------------------------------------------------------------------

CREATE TABLE inventory_units (
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    -- Same format as 2a's skus.base_unit (catalogue::packaging::UnitCode).
    code            text        NOT NULL CHECK (code ~ '^[a-z][a-z_]{0,29}$'),
    name            text        NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    -- Counted in whole units. Only a discrete unit can be a base unit in 2b.
    discrete        boolean     NOT NULL,
    -- NULL for the seeded list; otherwise the steward who added the unit.
    created_by      uuid        REFERENCES users (id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, code)
);

-- Code and kind are what SKUs, conversions and stock history rely on; only the name may change.
CREATE FUNCTION guard_inventory_unit() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.organization_id, NEW.code, NEW.discrete)
            IS DISTINCT FROM (OLD.organization_id, OLD.code, OLD.discrete) THEN
        RAISE EXCEPTION 'an inventory unit''s code and kind cannot change'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER inventory_units_fixed BEFORE UPDATE ON inventory_units
    FOR EACH ROW EXECUTE FUNCTION guard_inventory_unit();

-- Unit names only: no pack sizes or factors are seeded (those come from people, reviewed).
CREATE FUNCTION seed_inventory_units(org uuid) RETURNS void LANGUAGE sql AS $$
    INSERT INTO inventory_units (organization_id, code, name, discrete) VALUES
        (org, 'tablet', 'Tablet', true),
        (org, 'capsule', 'Capsule', true),
        (org, 'bottle', 'Bottle', true),
        (org, 'vial', 'Vial', true),
        (org, 'ampoule', 'Ampoule', true),
        (org, 'sachet', 'Sachet', true),
        (org, 'tube', 'Tube', true),
        (org, 'strip', 'Strip', true),
        (org, 'pack', 'Pack', true),
        (org, 'box', 'Box', true),
        (org, 'carton', 'Carton', true),
        (org, 'piece', 'Piece', true)
    ON CONFLICT DO NOTHING;
$$;

CREATE FUNCTION seed_units_for_new_organization() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM seed_inventory_units(NEW.id);
    RETURN NEW;
END;
$$;

CREATE TRIGGER organizations_seed_units AFTER INSERT ON organizations
    FOR EACH ROW EXECUTE FUNCTION seed_units_for_new_organization();

SELECT seed_inventory_units(id) FROM organizations;

-- 2a accepted any well-formed code as a base unit; keep each one in use as a discrete unit.
INSERT INTO inventory_units (organization_id, code, name, discrete)
SELECT DISTINCT organization_id, base_unit, initcap(replace(base_unit, '_', ' ')), true
FROM skus
ON CONFLICT DO NOTHING;

-- ---------------------------------------------------------------------------
-- 2. skus.base_unit is a unit from the organization's list, and discrete
-- ---------------------------------------------------------------------------

-- The existing column keeps its codes (same format), so no new column or rewrite is needed.
ALTER TABLE skus ADD CONSTRAINT skus_base_unit_known
    FOREIGN KEY (organization_id, base_unit) REFERENCES inventory_units (organization_id, code);

CREATE INDEX skus_base_unit_idx ON skus (organization_id, base_unit);

-- A unit's kind never changes (guard_inventory_unit), so checking on write is enough.
CREATE FUNCTION guard_sku_base_unit_discrete() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM inventory_units
               WHERE organization_id = NEW.organization_id AND code = NEW.base_unit
                 AND NOT discrete) THEN
        RAISE EXCEPTION 'base unit % is measured; only discrete base units are supported',
            NEW.base_unit
            USING ERRCODE = 'check_violation', CONSTRAINT = 'skus_base_unit_discrete';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER skus_base_unit_discrete BEFORE INSERT OR UPDATE OF base_unit ON skus
    FOR EACH ROW EXECUTE FUNCTION guard_sku_base_unit_discrete();

-- ---------------------------------------------------------------------------
-- 3. sku_uoms: a SKU's units, each version its own reviewed record (ADR 0010 §1, §3)
-- ---------------------------------------------------------------------------

CREATE TABLE sku_uoms (
    id                 uuid             PRIMARY KEY,
    organization_id    uuid             NOT NULL REFERENCES organizations (id),
    sku_id             uuid             NOT NULL,
    unit_code          text             NOT NULL,
    conversion_version integer          NOT NULL CHECK (conversion_version > 0),
    -- One entered unit is numerator / denominator base units (catalogue::packaging::Conversion).
    -- A carton of 20 packs of 100 capsules is 2000 / 1.
    numerator          integer          NOT NULL CHECK (numerator > 0),
    denominator        integer          NOT NULL CHECK (denominator > 0),
    -- Break-pack is disabled (BD-03): each unit says what it may be used for.
    can_sell           boolean          NOT NULL,
    can_purchase       boolean          NOT NULL,
    order_multiple     integer          NOT NULL DEFAULT 1 CHECK (order_multiple > 0),
    -- How staff describe the unit ("carton of 20 packs"); the factor above is what counts.
    description        text             CHECK (description IS NULL OR length(btrim(description)) BETWEEN 1 AND 200),
    status             catalogue_status NOT NULL DEFAULT 'draft',
    version            integer          NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by         uuid             NOT NULL REFERENCES users (id),
    created_at         timestamptz      NOT NULL DEFAULT now(),
    updated_by         uuid             NOT NULL REFERENCES users (id),
    updated_at         timestamptz      NOT NULL DEFAULT now(),
    submitted_by       uuid             REFERENCES users (id),
    submitted_at       timestamptz,
    approved_by        uuid             REFERENCES users (id),
    approved_at        timestamptz,
    UNIQUE (organization_id, id),
    UNIQUE (sku_id, unit_code, conversion_version),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, unit_code) REFERENCES inventory_units (organization_id, code),
    -- Every base unit is discrete in 2b, so a unit holds a whole number of base units. Drop
    -- this when measured stock is configured.
    CONSTRAINT sku_uoms_whole_base_units CHECK (denominator = 1),
    CHECK ((submitted_by IS NULL) = (submitted_at IS NULL)),
    CHECK ((approved_by IS NULL) = (approved_at IS NULL)),
    CHECK (status = 'draft' OR submitted_by IS NOT NULL),
    CHECK (status NOT IN ('approved', 'inactive') OR approved_by IS NOT NULL),
    CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

-- One version in use and at most one being prepared per SKU and unit. Approving a new
-- version deactivates the old one in the same transaction; old versions stay readable.
CREATE UNIQUE INDEX sku_uoms_one_approved ON sku_uoms (sku_id, unit_code)
    WHERE status = 'approved';
CREATE UNIQUE INDEX sku_uoms_one_pending ON sku_uoms (sku_id, unit_code)
    WHERE status IN ('draft', 'in_review');
CREATE INDEX sku_uoms_sku_idx ON sku_uoms (organization_id, sku_id);
CREATE INDEX sku_uoms_unit_idx ON sku_uoms (organization_id, unit_code);

-- The base unit's own row (which carries its sale and purchase rules) is one base unit.
CREATE FUNCTION guard_sku_uom_factor() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.numerator <> NEW.denominator AND EXISTS (
            SELECT 1 FROM skus WHERE id = NEW.sku_id AND base_unit = NEW.unit_code) THEN
        RAISE EXCEPTION 'the base unit converts to exactly one base unit'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'sku_uoms_base_unit_is_one';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER sku_uoms_factor BEFORE INSERT OR UPDATE ON sku_uoms
    FOR EACH ROW EXECUTE FUNCTION guard_sku_uom_factor();

-- ---------------------------------------------------------------------------
-- 4. barcodes (ADR 0010 §4)
-- ---------------------------------------------------------------------------

-- GS1 mod-10, as catalogue::packaging: weights 3 and 1 alternate from the digit left of the
-- check digit. Only the GTIN lengths (8, 12, 13, 14) can pass.
CREATE FUNCTION gtin_check_digit_ok(digits text) RETURNS boolean
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT CASE WHEN digits ~ '^([0-9]{8}|[0-9]{12,14})$' THEN
        (10 - (SELECT sum(substr(digits, length(digits) - i, 1)::int
                          * CASE WHEN i % 2 = 1 THEN 3 ELSE 1 END)
               FROM generate_series(1, length(digits) - 1) AS i) % 10) % 10
            = right(digits, 1)::int
    ELSE false END;
$$;

-- Same as catalogue::packaging::barcode_key (a test compares them). A scan carries no
-- symbology, so the key depends on the text alone: a valid GTIN is padded to 14 digits.
CREATE FUNCTION barcode_key(code text) RETURNS text
LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT CASE WHEN gtin_check_digit_ok(code) THEN lpad(code, 14, '0') ELSE code END;
$$;

CREATE TABLE barcodes (
    id              uuid              PRIMARY KEY,
    organization_id uuid              NOT NULL REFERENCES organizations (id),
    sku_id          uuid              NOT NULL,
    -- The unit the barcode is printed on (pack, carton, or the base unit itself).
    unit_code       text              NOT NULL,
    -- As printed. Text, so leading zeros stay; visible ASCII only.
    barcode         text              NOT NULL CHECK (barcode ~ '^[!-~]{1,48}$'),
    symbology       barcode_symbology NOT NULL,
    lookup_key      text              NOT NULL GENERATED ALWAYS AS (barcode_key(barcode)) STORED,
    status          catalogue_status  NOT NULL DEFAULT 'draft',
    version         integer           NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by      uuid              NOT NULL REFERENCES users (id),
    created_at      timestamptz       NOT NULL DEFAULT now(),
    updated_by      uuid              NOT NULL REFERENCES users (id),
    updated_at      timestamptz       NOT NULL DEFAULT now(),
    submitted_by    uuid              REFERENCES users (id),
    submitted_at    timestamptz,
    approved_by     uuid              REFERENCES users (id),
    approved_at     timestamptz,
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    FOREIGN KEY (organization_id, unit_code) REFERENCES inventory_units (organization_id, code),
    CONSTRAINT barcodes_gtin_valid CHECK (
        symbology = 'internal'
        OR (gtin_check_digit_ok(barcode) AND length(barcode) = CASE symbology
                WHEN 'gtin8' THEN 8 WHEN 'gtin12' THEN 12 WHEN 'gtin13' THEN 13 ELSE 14 END)),
    CHECK ((submitted_by IS NULL) = (submitted_at IS NULL)),
    CHECK ((approved_by IS NULL) = (approved_at IS NULL)),
    CHECK (status = 'draft' OR submitted_by IS NOT NULL),
    CHECK (status NOT IN ('approved', 'inactive') OR approved_by IS NOT NULL),
    CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

-- A scan finds at most one SKU. Deactivated barcodes stay as history and free their number
-- (suppliers recycle GTINs); the application also refuses a code already pending.
CREATE UNIQUE INDEX barcodes_active_key ON barcodes (organization_id, lookup_key)
    WHERE status = 'approved';
CREATE INDEX barcodes_lookup_idx ON barcodes (organization_id, lookup_key);
CREATE INDEX barcodes_sku_idx ON barcodes (organization_id, sku_id);
CREATE INDEX barcodes_unit_idx ON barcodes (organization_id, unit_code);

-- ---------------------------------------------------------------------------
-- 5. aliases
-- ---------------------------------------------------------------------------

CREATE TABLE aliases (
    id               uuid             PRIMARY KEY,
    organization_id  uuid             NOT NULL REFERENCES organizations (id),
    owner_type       alias_owner      NOT NULL,
    -- Exactly one owner, as real foreign keys rather than a polymorphic id.
    ingredient_id    uuid,
    brand_id         uuid,
    product_id       uuid,
    sku_id           uuid,
    owner_id         uuid             NOT NULL
                                      GENERATED ALWAYS AS (COALESCE(ingredient_id, brand_id, product_id, sku_id)) STORED,
    alias            text             NOT NULL CHECK (length(btrim(alias)) BETWEEN 1 AND 200),
    -- catalogue::naming::normalize_name(alias): what search compares.
    normalized_alias text             NOT NULL CHECK (length(normalized_alias) BETWEEN 1 AND 200),
    -- Legacy and supplier wording is kept apart from staff entries.
    source           alias_source     NOT NULL,
    status           catalogue_status NOT NULL DEFAULT 'draft',
    version          integer          NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by       uuid             NOT NULL REFERENCES users (id),
    created_at       timestamptz      NOT NULL DEFAULT now(),
    updated_by       uuid             NOT NULL REFERENCES users (id),
    updated_at       timestamptz      NOT NULL DEFAULT now(),
    submitted_by     uuid             REFERENCES users (id),
    submitted_at     timestamptz,
    approved_by      uuid             REFERENCES users (id),
    approved_at      timestamptz,
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, ingredient_id) REFERENCES ingredients (organization_id, id),
    FOREIGN KEY (organization_id, brand_id) REFERENCES brands (organization_id, id),
    FOREIGN KEY (organization_id, product_id) REFERENCES products (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    CONSTRAINT aliases_one_owner CHECK (
        num_nonnulls(ingredient_id, brand_id, product_id, sku_id) = 1
        AND CASE owner_type
                WHEN 'ingredient' THEN ingredient_id IS NOT NULL
                WHEN 'brand' THEN brand_id IS NOT NULL
                WHEN 'product' THEN product_id IS NOT NULL
                WHEN 'sku' THEN sku_id IS NOT NULL
            END),
    CHECK ((submitted_by IS NULL) = (submitted_at IS NULL)),
    CHECK ((approved_by IS NULL) = (approved_at IS NULL)),
    CHECK (status = 'draft' OR submitted_by IS NOT NULL),
    CHECK (status NOT IN ('approved', 'inactive') OR approved_by IS NOT NULL),
    CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

-- An alias may repeat across owners (search shows the ambiguity), not on one owner.
CREATE UNIQUE INDEX aliases_once_per_owner
    ON aliases (organization_id, owner_type, owner_id, normalized_alias)
    WHERE status <> 'inactive';
CREATE INDEX aliases_search_idx ON aliases (organization_id, normalized_alias);
CREATE INDEX aliases_ingredient_idx ON aliases (organization_id, ingredient_id);
CREATE INDEX aliases_brand_idx ON aliases (organization_id, brand_id);
CREATE INDEX aliases_product_idx ON aliases (organization_id, product_id);
CREATE INDEX aliases_sku_idx ON aliases (organization_id, sku_id);

-- ---------------------------------------------------------------------------
-- 6. Review guards shared by the three record kinds
-- ---------------------------------------------------------------------------

CREATE TRIGGER sku_uoms_status_transition BEFORE INSERT OR UPDATE OF status ON sku_uoms
    FOR EACH ROW EXECUTE FUNCTION guard_status_transition();
CREATE TRIGGER barcodes_status_transition BEFORE INSERT OR UPDATE OF status ON barcodes
    FOR EACH ROW EXECUTE FUNCTION guard_status_transition();
CREATE TRIGGER aliases_status_transition BEFORE INSERT OR UPDATE OF status ON aliases
    FOR EACH ROW EXECUTE FUNCTION guard_status_transition();

-- Everything except review state is frozen once a record leaves draft: a different factor,
-- rule, code or alias is a new record, reviewed again (ADR 0010 §1).
-- Generated columns are left out: they follow frozen columns, and a BEFORE trigger sees them
-- as not yet computed in NEW.
CREATE FUNCTION guard_packaging_frozen() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    review_columns constant text[] := ARRAY['status', 'version', 'updated_by', 'updated_at',
        'submitted_by', 'submitted_at', 'approved_by', 'approved_at', 'lookup_key', 'owner_id'];
BEGIN
    IF OLD.status <> 'draft'
            AND to_jsonb(NEW) - review_columns IS DISTINCT FROM to_jsonb(OLD) - review_columns THEN
        PERFORM raise_identity_frozen(TG_TABLE_NAME);
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER sku_uoms_frozen BEFORE UPDATE ON sku_uoms
    FOR EACH ROW EXECUTE FUNCTION guard_packaging_frozen();
CREATE TRIGGER barcodes_frozen BEFORE UPDATE ON barcodes
    FOR EACH ROW EXECUTE FUNCTION guard_packaging_frozen();
CREATE TRIGGER aliases_frozen BEFORE UPDATE ON aliases
    FOR EACH ROW EXECUTE FUNCTION guard_packaging_frozen();

-- Approval needs approved parents: a unit needs its SKU, a barcode needs an approved unit of
-- its SKU (the base unit has its own row), an alias needs its owner.
CREATE FUNCTION guard_packaging_parents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_TABLE_NAME = 'sku_uoms' THEN
        IF NOT EXISTS (SELECT 1 FROM skus WHERE id = NEW.sku_id AND status = 'approved') THEN
            PERFORM raise_parent_unapproved('sku unit', 'sku');
        END IF;
    ELSIF TG_TABLE_NAME = 'barcodes' THEN
        IF NOT EXISTS (SELECT 1 FROM sku_uoms
                       WHERE sku_id = NEW.sku_id AND unit_code = NEW.unit_code
                         AND status = 'approved') THEN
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

CREATE TRIGGER sku_uoms_parents_approved BEFORE UPDATE OF status ON sku_uoms
    FOR EACH ROW WHEN (NEW.status = 'approved' AND OLD.status <> 'approved')
    EXECUTE FUNCTION guard_packaging_parents();
CREATE TRIGGER barcodes_parents_approved BEFORE UPDATE OF status ON barcodes
    FOR EACH ROW WHEN (NEW.status = 'approved' AND OLD.status <> 'approved')
    EXECUTE FUNCTION guard_packaging_parents();
CREATE TRIGGER aliases_parents_approved BEFORE UPDATE OF status ON aliases
    FOR EACH ROW WHEN (NEW.status = 'approved' AND OLD.status <> 'approved')
    EXECUTE FUNCTION guard_packaging_parents();
