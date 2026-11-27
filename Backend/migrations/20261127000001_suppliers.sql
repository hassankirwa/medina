-- Increment 7 core, step 7.1 (ADR 0013): suppliers, their contacts and what each sells.
-- Prototype suppliers are dummies and carry `synthetic = true` (BD-31).

CREATE TABLE suppliers (
    id                 uuid        PRIMARY KEY,
    organization_id    uuid        NOT NULL REFERENCES organizations (id),
    -- The legacy supplier code shape: A-Z, 0-9, '-' and '_', upper case.
    code               text        NOT NULL CHECK (code ~ '^[A-Z0-9][A-Z0-9_-]{0,19}$'),
    name               text        NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    payment_terms_days integer     CHECK (payment_terms_days BETWEEN 0 AND 365),
    blocked            boolean     NOT NULL DEFAULT false,
    blocked_reason     text        CHECK (blocked_reason IS NULL
                                          OR length(btrim(blocked_reason)) BETWEEN 1 AND 500),
    -- A made-up supplier for development and the prototype; never changes.
    synthetic          boolean     NOT NULL,
    active             boolean     NOT NULL DEFAULT true,
    version            integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by         uuid        NOT NULL REFERENCES users (id),
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_by         uuid        NOT NULL REFERENCES users (id),
    updated_at         timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT suppliers_code_unique UNIQUE (organization_id, code),
    UNIQUE (organization_id, id),
    CONSTRAINT suppliers_block_has_reason CHECK (blocked = (blocked_reason IS NOT NULL))
);

CREATE FUNCTION guard_supplier_synthetic() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.synthetic IS DISTINCT FROM OLD.synthetic OR NEW.code IS DISTINCT FROM OLD.code
       OR NEW.organization_id IS DISTINCT FROM OLD.organization_id THEN
        RAISE EXCEPTION 'a supplier''s code, organization and synthetic flag never change'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER suppliers_fixed_identity BEFORE UPDATE ON suppliers
    FOR EACH ROW EXECUTE FUNCTION guard_supplier_synthetic();

CREATE TRIGGER suppliers_no_delete BEFORE DELETE ON suppliers
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- People to call at a supplier. Replaced as a set when the supplier is edited.
CREATE TABLE supplier_contacts (
    id              uuid     PRIMARY KEY,
    organization_id uuid     NOT NULL,
    supplier_id     uuid     NOT NULL,
    position        smallint NOT NULL CHECK (position BETWEEN 1 AND 20),
    name            text     NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    role            text     CHECK (role IS NULL OR length(btrim(role)) BETWEEN 1 AND 100),
    phone           text     CHECK (phone IS NULL OR phone ~ '^\+?[0-9][0-9 ()-]{3,30}$'),
    email           text     CHECK (email IS NULL
                                    OR (length(email) <= 254 AND email ~ '^[^@\s]+@[^@\s]+\.[^@\s]+$')),
    UNIQUE (supplier_id, position),
    FOREIGN KEY (organization_id, supplier_id) REFERENCES suppliers (organization_id, id)
);

-- What a supplier sells: one SKU in one purchase unit (an approved, purchasable `sku_uoms`
-- unit, checked by the application when the item is saved and again when it is ordered).
CREATE TABLE supplier_items (
    id                 uuid        PRIMARY KEY,
    organization_id    uuid        NOT NULL,
    supplier_id        uuid        NOT NULL,
    sku_id             uuid        NOT NULL,
    unit_code          text        NOT NULL CHECK (unit_code ~ '^[a-z][a-z_]{0,29}$'),
    -- The supplier's own code for the item, as on their invoices.
    supplier_item_code text        CHECK (supplier_item_code IS NULL
                                          OR length(btrim(supplier_item_code)) BETWEEN 1 AND 50),
    preferred          boolean     NOT NULL DEFAULT false,
    active             boolean     NOT NULL DEFAULT true,
    version            integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by         uuid        NOT NULL REFERENCES users (id),
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_by         uuid        NOT NULL REFERENCES users (id),
    updated_at         timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, supplier_id, id),
    FOREIGN KEY (organization_id, supplier_id) REFERENCES suppliers (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id)
);

CREATE FUNCTION guard_supplier_item_identity() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.supplier_id IS DISTINCT FROM OLD.supplier_id OR NEW.sku_id IS DISTINCT FROM OLD.sku_id
       OR NEW.unit_code IS DISTINCT FROM OLD.unit_code
       OR NEW.organization_id IS DISTINCT FROM OLD.organization_id THEN
        RAISE EXCEPTION 'a supplier item''s supplier, SKU and unit never change'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER supplier_items_fixed_identity BEFORE UPDATE ON supplier_items
    FOR EACH ROW EXECUTE FUNCTION guard_supplier_item_identity();

CREATE TRIGGER supplier_items_no_delete BEFORE DELETE ON supplier_items
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- One active item per supplier, SKU and unit.
CREATE UNIQUE INDEX supplier_items_one_active
    ON supplier_items (organization_id, supplier_id, sku_id, unit_code) WHERE active;
-- A supplier's own code names one active item.
CREATE UNIQUE INDEX supplier_items_code_unique
    ON supplier_items (organization_id, supplier_id, upper(supplier_item_code))
    WHERE active AND supplier_item_code IS NOT NULL;
-- At most one preferred supplier per SKU and unit.
CREATE UNIQUE INDEX supplier_items_one_preferred
    ON supplier_items (organization_id, sku_id, unit_code) WHERE active AND preferred;
CREATE INDEX supplier_items_sku_idx ON supplier_items (organization_id, sku_id);
