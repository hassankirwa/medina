-- Increment 2a: catalogue core (ADR 0009).
-- Ingredient → formulation → product → SKU, each with the same review lifecycle.
-- The application enforces the rules first; the guards here keep them true for every writer
-- (API, worker, CLI, imports, manual SQL).

-- ---------------------------------------------------------------------------
-- Vocabularies (must match medina_domain::catalogue; a test enforces equality)
-- ---------------------------------------------------------------------------

CREATE TYPE catalogue_status AS ENUM ('draft', 'in_review', 'approved', 'inactive');
CREATE TYPE review_action AS ENUM ('submit', 'approve', 'reject', 'deactivate');
CREATE TYPE catalogue_entity AS ENUM
    ('ingredient', 'manufacturer', 'brand', 'formulation', 'product', 'sku');

CREATE TYPE dosage_form AS ENUM (
    'tablet', 'capsule', 'syrup', 'suspension', 'solution', 'powder', 'injection', 'cream',
    'ointment', 'gel', 'lotion', 'drops', 'spray', 'inhaler', 'suppository', 'pessary',
    'patch', 'lozenge', 'granules');
CREATE TYPE administration_route AS ENUM (
    'oral', 'sublingual', 'buccal', 'topical', 'transdermal', 'ophthalmic', 'otic', 'nasal',
    'inhalation', 'intravenous', 'intramuscular', 'subcutaneous', 'rectal', 'vaginal');
CREATE TYPE release_type AS ENUM
    ('immediate', 'extended', 'delayed', 'modified', 'not_applicable');
CREATE TYPE product_kind AS ENUM ('medicine', 'device', 'other');
CREATE TYPE measurement_unit AS ENUM ('mcg', 'mg', 'g', 'ml', 'iu', 'mmol', 'percent');

-- Exact positive amount as PositiveAmount allows: > 0, at most 6 decimals, 12 integer digits.
-- Plain `numeric` (not numeric(18,6)) so excess precision is refused, not silently rounded.
CREATE DOMAIN exact_amount AS numeric
    CHECK (VALUE > 0 AND VALUE < 1000000000000 AND scale(VALUE) <= 6);

-- ---------------------------------------------------------------------------
-- Shared guards
-- ---------------------------------------------------------------------------

CREATE FUNCTION reject_append_only_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION '% is append-only', TG_TABLE_NAME USING ERRCODE = 'insufficient_privilege';
END;
$$;

-- Raised when approved identity would change (ADR 0009 §3). New SKU or version instead.
CREATE FUNCTION raise_identity_frozen(entity text) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'identity of a % is frozen once it leaves draft', entity
        USING ERRCODE = 'check_violation';
END;
$$;

-- ---------------------------------------------------------------------------
-- Review columns, repeated on each catalogue table:
--   created_by/updated_by  who drafted / last edited (both are "makers")
--   submitted_by/at        set on submit; approved_by/at set on approve
-- CHECKs keep them consistent with status; approver <> submitter is the last-line
-- four-eyes guard (the application also excludes drafter and editors).
-- ---------------------------------------------------------------------------

CREATE TABLE ingredients (
    id              uuid             PRIMARY KEY,
    organization_id uuid             NOT NULL REFERENCES organizations (id),
    name            text             NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    -- Comparison form from catalogue::naming::normalize_name. Unique: one record per ingredient.
    normalized_name text             NOT NULL CHECK (length(normalized_name) BETWEEN 1 AND 200),
    status          catalogue_status NOT NULL DEFAULT 'draft',
    version         integer          NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by      uuid             NOT NULL REFERENCES users (id),
    created_at      timestamptz      NOT NULL DEFAULT now(),
    updated_by      uuid             NOT NULL REFERENCES users (id),
    updated_at      timestamptz      NOT NULL DEFAULT now(),
    submitted_by    uuid             REFERENCES users (id),
    submitted_at    timestamptz,
    approved_by     uuid             REFERENCES users (id),
    approved_at     timestamptz,
    UNIQUE (organization_id, normalized_name),
    UNIQUE (organization_id, id),
    CHECK ((submitted_by IS NULL) = (submitted_at IS NULL)),
    CHECK ((approved_by IS NULL) = (approved_at IS NULL)),
    CHECK (status = 'draft' OR submitted_by IS NOT NULL),
    CHECK (status NOT IN ('approved', 'inactive') OR approved_by IS NOT NULL),
    CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

CREATE TABLE manufacturers (
    id              uuid             PRIMARY KEY,
    organization_id uuid             NOT NULL REFERENCES organizations (id),
    name            text             NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    normalized_name text             NOT NULL CHECK (length(normalized_name) BETWEEN 1 AND 200),
    -- ISO 3166-1 alpha-2, optional.
    country_code    text             CHECK (country_code ~ '^[A-Z]{2}$'),
    status          catalogue_status NOT NULL DEFAULT 'draft',
    version         integer          NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by      uuid             NOT NULL REFERENCES users (id),
    created_at      timestamptz      NOT NULL DEFAULT now(),
    updated_by      uuid             NOT NULL REFERENCES users (id),
    updated_at      timestamptz      NOT NULL DEFAULT now(),
    submitted_by    uuid             REFERENCES users (id),
    submitted_at    timestamptz,
    approved_by     uuid             REFERENCES users (id),
    approved_at     timestamptz,
    UNIQUE (organization_id, normalized_name),
    UNIQUE (organization_id, id),
    CHECK ((submitted_by IS NULL) = (submitted_at IS NULL)),
    CHECK ((approved_by IS NULL) = (approved_at IS NULL)),
    CHECK (status = 'draft' OR submitted_by IS NOT NULL),
    CHECK (status NOT IN ('approved', 'inactive') OR approved_by IS NOT NULL),
    CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

CREATE TABLE brands (
    id              uuid             PRIMARY KEY,
    organization_id uuid             NOT NULL REFERENCES organizations (id),
    name            text             NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    normalized_name text             NOT NULL CHECK (length(normalized_name) BETWEEN 1 AND 200),
    -- Optional: the brand owner, when known.
    manufacturer_id uuid,
    status          catalogue_status NOT NULL DEFAULT 'draft',
    version         integer          NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by      uuid             NOT NULL REFERENCES users (id),
    created_at      timestamptz      NOT NULL DEFAULT now(),
    updated_by      uuid             NOT NULL REFERENCES users (id),
    updated_at      timestamptz      NOT NULL DEFAULT now(),
    submitted_by    uuid             REFERENCES users (id),
    submitted_at    timestamptz,
    approved_by     uuid             REFERENCES users (id),
    approved_at     timestamptz,
    -- The same brand name may belong to different manufacturers, but not twice to one.
    UNIQUE NULLS NOT DISTINCT (organization_id, normalized_name, manufacturer_id),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, manufacturer_id) REFERENCES manufacturers (organization_id, id),
    CHECK ((submitted_by IS NULL) = (submitted_at IS NULL)),
    CHECK ((approved_by IS NULL) = (approved_at IS NULL)),
    CHECK (status = 'draft' OR submitted_by IS NOT NULL),
    CHECK (status NOT IN ('approved', 'inactive') OR approved_by IS NOT NULL),
    CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

CREATE TABLE formulations (
    id              uuid                 PRIMARY KEY,
    organization_id uuid                 NOT NULL REFERENCES organizations (id),
    dosage_form     dosage_form          NOT NULL,
    route           administration_route NOT NULL,
    release_type    release_type         NOT NULL,
    -- Generated from approved fields (catalogue::identity::formulation_label).
    display_label   text                 NOT NULL CHECK (length(btrim(display_label)) BETWEEN 1 AND 500),
    -- FormulationIdentity::key(). Not unique: equal keys raise a duplicate flag for a person.
    identity_key    text                 NOT NULL CHECK (length(identity_key) BETWEEN 1 AND 4000),
    status          catalogue_status     NOT NULL DEFAULT 'draft',
    version         integer              NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by      uuid                 NOT NULL REFERENCES users (id),
    created_at      timestamptz          NOT NULL DEFAULT now(),
    updated_by      uuid                 NOT NULL REFERENCES users (id),
    updated_at      timestamptz          NOT NULL DEFAULT now(),
    submitted_by    uuid                 REFERENCES users (id),
    submitted_at    timestamptz,
    approved_by     uuid                 REFERENCES users (id),
    approved_at     timestamptz,
    UNIQUE (organization_id, id),
    CHECK ((submitted_by IS NULL) = (submitted_at IS NULL)),
    CHECK ((approved_by IS NULL) = (approved_at IS NULL)),
    CHECK (status = 'draft' OR submitted_by IS NOT NULL),
    CHECK (status NOT IN ('approved', 'inactive') OR approved_by IS NOT NULL),
    CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

CREATE INDEX formulations_identity_idx ON formulations (organization_id, identity_key);

-- One row per active ingredient; combinations have several. Strength as Strength allows.
CREATE TABLE formulation_ingredients (
    organization_id uuid             NOT NULL,
    formulation_id  uuid             NOT NULL,
    ingredient_id   uuid             NOT NULL,
    amount          exact_amount     NOT NULL,
    unit            measurement_unit NOT NULL,
    per_amount      exact_amount,
    per_unit        measurement_unit,
    PRIMARY KEY (formulation_id, ingredient_id),
    FOREIGN KEY (organization_id, formulation_id) REFERENCES formulations (organization_id, id),
    FOREIGN KEY (organization_id, ingredient_id) REFERENCES ingredients (organization_id, id),
    CHECK ((per_amount IS NULL) = (per_unit IS NULL)),
    CHECK (unit <> 'percent' OR per_unit IS NULL),
    CHECK (per_unit IS NULL OR per_unit IN ('mcg', 'mg', 'g', 'ml'))
);

CREATE INDEX formulation_ingredients_ingredient_idx
    ON formulation_ingredients (organization_id, ingredient_id);

CREATE TABLE products (
    id                uuid             PRIMARY KEY,
    organization_id   uuid             NOT NULL REFERENCES organizations (id),
    product_kind      product_kind     NOT NULL,
    formulation_id    uuid,
    manufacturer_id   uuid             NOT NULL,
    brand_id          uuid,
    -- catalogue::identity::DeviceAttributes, devices only. Typed in the domain; JSON here
    -- because the attributes differ by device type (PRD §7 allows controlled metadata).
    device_attributes jsonb,
    -- Source wording kept verbatim (OriginalLabel), e.g. a supplier or legacy description.
    original_label    text             CHECK (original_label IS NULL OR length(original_label) BETWEEN 1 AND 500),
    display_label     text             NOT NULL CHECK (length(btrim(display_label)) BETWEEN 1 AND 500),
    identity_key      text             NOT NULL CHECK (length(identity_key) BETWEEN 1 AND 4000),
    status            catalogue_status NOT NULL DEFAULT 'draft',
    version           integer          NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by        uuid             NOT NULL REFERENCES users (id),
    created_at        timestamptz      NOT NULL DEFAULT now(),
    updated_by        uuid             NOT NULL REFERENCES users (id),
    updated_at        timestamptz      NOT NULL DEFAULT now(),
    submitted_by      uuid             REFERENCES users (id),
    submitted_at      timestamptz,
    approved_by       uuid             REFERENCES users (id),
    approved_at       timestamptz,
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, formulation_id) REFERENCES formulations (organization_id, id),
    FOREIGN KEY (organization_id, manufacturer_id) REFERENCES manufacturers (organization_id, id),
    FOREIGN KEY (organization_id, brand_id) REFERENCES brands (organization_id, id),
    -- ProductShape: medicine ⇔ formulation, device ⇔ attributes. No invented ingredients.
    CHECK ((product_kind = 'medicine') = (formulation_id IS NOT NULL)),
    CHECK ((product_kind = 'device') = (device_attributes IS NOT NULL)),
    CHECK (device_attributes IS NULL OR jsonb_typeof(device_attributes) = 'object'),
    CHECK ((submitted_by IS NULL) = (submitted_at IS NULL)),
    CHECK ((approved_by IS NULL) = (approved_at IS NULL)),
    CHECK (status = 'draft' OR submitted_by IS NOT NULL),
    CHECK (status NOT IN ('approved', 'inactive') OR approved_by IS NOT NULL),
    CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

CREATE INDEX products_identity_idx ON products (organization_id, identity_key);
CREATE INDEX products_formulation_idx ON products (organization_id, formulation_id);

-- Stock codes (SKU-000123) come from one sequence: never reused, independent of names.
CREATE SEQUENCE sku_stock_code_seq AS bigint MINVALUE 1 MAXVALUE 999999999999999999;

CREATE TABLE skus (
    id              uuid             PRIMARY KEY,
    organization_id uuid             NOT NULL REFERENCES organizations (id),
    product_id      uuid             NOT NULL,
    -- Number behind StockCode; displayed as SKU-%06d.
    stock_code      bigint           NOT NULL DEFAULT nextval('sku_stock_code_seq')
                                     CHECK (stock_code BETWEEN 1 AND 999999999999999999),
    -- Base stock unit code. Plain text until increment 2b adds inventory_units and a FK.
    base_unit       text             NOT NULL CHECK (base_unit ~ '^[a-z][a-z_]{0,29}$'),
    presentation    text             NOT NULL CHECK (length(btrim(presentation)) BETWEEN 1 AND 200),
    -- Pack contents, information only (a 60 mL bottle is one bottle, not 60 stock units).
    contents_amount exact_amount,
    contents_unit   measurement_unit,
    display_label   text             NOT NULL CHECK (length(btrim(display_label)) BETWEEN 1 AND 500),
    identity_key    text             NOT NULL CHECK (length(identity_key) BETWEEN 1 AND 4000),
    status          catalogue_status NOT NULL DEFAULT 'draft',
    version         integer          NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by      uuid             NOT NULL REFERENCES users (id),
    created_at      timestamptz      NOT NULL DEFAULT now(),
    updated_by      uuid             NOT NULL REFERENCES users (id),
    updated_at      timestamptz      NOT NULL DEFAULT now(),
    submitted_by    uuid             REFERENCES users (id),
    submitted_at    timestamptz,
    approved_by     uuid             REFERENCES users (id),
    approved_at     timestamptz,
    UNIQUE (organization_id, stock_code),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, product_id) REFERENCES products (organization_id, id),
    CHECK ((contents_amount IS NULL) = (contents_unit IS NULL)),
    CHECK (contents_unit IS NULL OR contents_unit IN ('mcg', 'mg', 'g', 'ml')),
    CHECK ((submitted_by IS NULL) = (submitted_at IS NULL)),
    CHECK ((approved_by IS NULL) = (approved_at IS NULL)),
    CHECK (status = 'draft' OR submitted_by IS NOT NULL),
    CHECK (status NOT IN ('approved', 'inactive') OR approved_by IS NOT NULL),
    CHECK (approved_by IS NULL OR approved_by <> submitted_by)
);

CREATE INDEX skus_identity_idx ON skus (organization_id, identity_key);
CREATE INDEX skus_product_idx ON skus (organization_id, product_id);
CREATE INDEX skus_status_idx ON skus (organization_id, status);

-- ---------------------------------------------------------------------------
-- Approved identity is frozen (ADR 0009 §3). Only drafts change identity columns.
-- ---------------------------------------------------------------------------

CREATE FUNCTION guard_named_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status <> 'draft' AND NEW.normalized_name IS DISTINCT FROM OLD.normalized_name THEN
        PERFORM raise_identity_frozen(TG_TABLE_NAME);
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER ingredients_identity_frozen BEFORE UPDATE ON ingredients
    FOR EACH ROW EXECUTE FUNCTION guard_named_identity();
CREATE TRIGGER manufacturers_identity_frozen BEFORE UPDATE ON manufacturers
    FOR EACH ROW EXECUTE FUNCTION guard_named_identity();

CREATE FUNCTION guard_brand_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status <> 'draft' AND (NEW.normalized_name, NEW.manufacturer_id)
            IS DISTINCT FROM (OLD.normalized_name, OLD.manufacturer_id) THEN
        PERFORM raise_identity_frozen('brand');
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER brands_identity_frozen BEFORE UPDATE ON brands
    FOR EACH ROW EXECUTE FUNCTION guard_brand_identity();

CREATE FUNCTION guard_formulation_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status <> 'draft' AND (NEW.dosage_form, NEW.route, NEW.release_type, NEW.identity_key)
            IS DISTINCT FROM (OLD.dosage_form, OLD.route, OLD.release_type, OLD.identity_key) THEN
        PERFORM raise_identity_frozen('formulation');
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER formulations_identity_frozen BEFORE UPDATE ON formulations
    FOR EACH ROW EXECUTE FUNCTION guard_formulation_identity();

-- Ingredient rows are identity: they change only while their formulation is a draft.
CREATE FUNCTION guard_formulation_ingredients() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    parent_status catalogue_status;
BEGIN
    SELECT status INTO parent_status FROM formulations
        WHERE id = COALESCE(NEW.formulation_id, OLD.formulation_id);
    IF parent_status IS DISTINCT FROM 'draft' THEN
        PERFORM raise_identity_frozen('formulation');
    END IF;
    RETURN COALESCE(NEW, OLD);
END;
$$;

CREATE TRIGGER formulation_ingredients_frozen
    BEFORE INSERT OR UPDATE OR DELETE ON formulation_ingredients
    FOR EACH ROW EXECUTE FUNCTION guard_formulation_ingredients();

CREATE FUNCTION guard_product_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status <> 'draft' AND (NEW.product_kind, NEW.formulation_id, NEW.manufacturer_id,
            NEW.brand_id, NEW.device_attributes, NEW.identity_key)
            IS DISTINCT FROM (OLD.product_kind, OLD.formulation_id, OLD.manufacturer_id,
            OLD.brand_id, OLD.device_attributes, OLD.identity_key) THEN
        PERFORM raise_identity_frozen('product');
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER products_identity_frozen BEFORE UPDATE ON products
    FOR EACH ROW EXECUTE FUNCTION guard_product_identity();

CREATE FUNCTION guard_sku_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status <> 'draft' AND (NEW.product_id, NEW.stock_code, NEW.base_unit,
            NEW.presentation, NEW.contents_amount, NEW.contents_unit, NEW.identity_key)
            IS DISTINCT FROM (OLD.product_id, OLD.stock_code, OLD.base_unit,
            OLD.presentation, OLD.contents_amount, OLD.contents_unit, OLD.identity_key) THEN
        PERFORM raise_identity_frozen('sku');
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER skus_identity_frozen BEFORE UPDATE ON skus
    FOR EACH ROW EXECUTE FUNCTION guard_sku_identity();

-- ---------------------------------------------------------------------------
-- Approval needs approved parents: nothing unreviewed sits under an approved record.
-- ---------------------------------------------------------------------------

CREATE FUNCTION raise_parent_unapproved(entity text, parent text) RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'cannot approve a % whose % is not approved', entity, parent
        USING ERRCODE = 'check_violation';
END;
$$;

CREATE FUNCTION guard_brand_parents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.manufacturer_id IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM manufacturers WHERE id = NEW.manufacturer_id AND status = 'approved') THEN
        PERFORM raise_parent_unapproved('brand', 'manufacturer');
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER brands_parents_approved BEFORE UPDATE OF status ON brands
    FOR EACH ROW WHEN (NEW.status = 'approved' AND OLD.status <> 'approved')
    EXECUTE FUNCTION guard_brand_parents();
-- Also on insert, so a row written straight as approved cannot skip the check.
CREATE TRIGGER brands_parents_approved_insert BEFORE INSERT ON brands
    FOR EACH ROW WHEN (NEW.status = 'approved') EXECUTE FUNCTION guard_brand_parents();

CREATE FUNCTION guard_formulation_parents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM formulation_ingredients WHERE formulation_id = NEW.id) THEN
        RAISE EXCEPTION 'cannot approve a formulation without ingredients'
            USING ERRCODE = 'check_violation';
    END IF;
    IF EXISTS (SELECT 1 FROM formulation_ingredients fi JOIN ingredients i ON i.id = fi.ingredient_id
               WHERE fi.formulation_id = NEW.id AND i.status <> 'approved') THEN
        PERFORM raise_parent_unapproved('formulation', 'ingredient');
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER formulations_parents_approved BEFORE UPDATE OF status ON formulations
    FOR EACH ROW WHEN (NEW.status = 'approved' AND OLD.status <> 'approved')
    EXECUTE FUNCTION guard_formulation_parents();
-- Also on insert, so a row written straight as approved cannot skip the check.
CREATE TRIGGER formulations_parents_approved_insert BEFORE INSERT ON formulations
    FOR EACH ROW WHEN (NEW.status = 'approved') EXECUTE FUNCTION guard_formulation_parents();

CREATE FUNCTION guard_product_parents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.formulation_id IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM formulations WHERE id = NEW.formulation_id AND status = 'approved') THEN
        PERFORM raise_parent_unapproved('product', 'formulation');
    END IF;
    IF NOT EXISTS (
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

CREATE TRIGGER products_parents_approved BEFORE UPDATE OF status ON products
    FOR EACH ROW WHEN (NEW.status = 'approved' AND OLD.status <> 'approved')
    EXECUTE FUNCTION guard_product_parents();
-- Also on insert, so a row written straight as approved cannot skip the check.
CREATE TRIGGER products_parents_approved_insert BEFORE INSERT ON products
    FOR EACH ROW WHEN (NEW.status = 'approved') EXECUTE FUNCTION guard_product_parents();

CREATE FUNCTION guard_sku_parents() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM products WHERE id = NEW.product_id AND status = 'approved') THEN
        PERFORM raise_parent_unapproved('sku', 'product');
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER skus_parents_approved BEFORE UPDATE OF status ON skus
    FOR EACH ROW WHEN (NEW.status = 'approved' AND OLD.status <> 'approved')
    EXECUTE FUNCTION guard_sku_parents();
-- Also on insert, so a row written straight as approved cannot skip the check.
CREATE TRIGGER skus_parents_approved_insert BEFORE INSERT ON skus
    FOR EACH ROW WHEN (NEW.status = 'approved') EXECUTE FUNCTION guard_sku_parents();

-- ---------------------------------------------------------------------------
-- Review history (append-only) and duplicate flags
-- ---------------------------------------------------------------------------

CREATE TABLE catalogue_reviews (
    id              uuid             PRIMARY KEY,
    organization_id uuid             NOT NULL REFERENCES organizations (id),
    entity          catalogue_entity NOT NULL,
    -- Polymorphic: the store writes it in the same transaction as the record's status change.
    entity_id       uuid             NOT NULL,
    action          review_action    NOT NULL,
    from_status     catalogue_status NOT NULL,
    to_status       catalogue_status NOT NULL,
    actor_user_id   uuid             NOT NULL REFERENCES users (id),
    comment         text             CHECK (comment IS NULL OR length(btrim(comment)) BETWEEN 1 AND 2000),
    occurred_at     timestamptz      NOT NULL DEFAULT now(),
    -- Sending work back or retiring an approved record needs a reason.
    CHECK (action NOT IN ('reject', 'deactivate') OR comment IS NOT NULL)
);

CREATE INDEX catalogue_reviews_entity_idx
    ON catalogue_reviews (organization_id, entity, entity_id, occurred_at);

CREATE TRIGGER catalogue_reviews_append_only
    BEFORE UPDATE OR DELETE ON catalogue_reviews
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TRIGGER catalogue_reviews_no_truncate
    BEFORE TRUNCATE ON catalogue_reviews
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

CREATE TYPE duplicate_resolution AS ENUM ('open', 'not_duplicate', 'duplicate');

-- Raised when a record's identity key matches another's (ADR 0009 §5). Approval waits until
-- a person resolves every open flag on the record. Records are never merged.
CREATE TABLE catalogue_duplicate_flags (
    id              uuid                 PRIMARY KEY,
    organization_id uuid                 NOT NULL REFERENCES organizations (id),
    entity          catalogue_entity     NOT NULL,
    entity_id       uuid                 NOT NULL,
    candidate_id    uuid                 NOT NULL,
    reason          text                 NOT NULL CHECK (reason ~ '^[a-z][a-z_]{0,49}$'),
    resolution      duplicate_resolution NOT NULL DEFAULT 'open',
    resolved_by     uuid                 REFERENCES users (id),
    resolved_at     timestamptz,
    resolution_note text                 CHECK (resolution_note IS NULL OR length(btrim(resolution_note)) BETWEEN 1 AND 2000),
    created_at      timestamptz          NOT NULL DEFAULT now(),
    version         integer              NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, entity, entity_id, candidate_id),
    CHECK (entity_id <> candidate_id),
    CHECK ((resolution = 'open') = (resolved_by IS NULL)),
    CHECK ((resolved_by IS NULL) = (resolved_at IS NULL))
);

CREATE INDEX catalogue_duplicate_flags_open_idx
    ON catalogue_duplicate_flags (organization_id, entity, entity_id) WHERE resolution = 'open';
