-- Products module, phase 1 (product owner, 2026-12-05; BD-41 provisional).
--
-- A product's profile: what the screens show and filter by that is not identity (ADR 0009
-- §3). Category, schedule, PPB registration number, storage instructions and cold chain.
-- Kept in a table of its own so a profile edit never touches the product row: it does not
-- bump the product's version, does not make the editor a "maker" of the product for the
-- four-eyes rule, and cannot reach the identity guard. Phase 1 has no approval step for
-- profile edits (BD-41); every change is versioned and audited.

-- An organization's own list of categories ("Analgesics", "Antibiotics"…), kept by those
-- who draft catalogue records. Names are compared ignoring case and repeated spaces.
CREATE TABLE product_categories (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    name            text        NOT NULL
                                CHECK (length(name) BETWEEN 1 AND 100 AND name = btrim(name)),
    name_key        text        GENERATED ALWAYS AS (lower(regexp_replace(name, '\s+', ' ', 'g'))) STORED,
    created_by      uuid        NOT NULL REFERENCES users (id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    CONSTRAINT product_categories_name_unique UNIQUE (organization_id, name_key)
);

-- Over the counter, or prescription only. Pharmacy-only and controlled classes wait for
-- BD-34.
CREATE TYPE product_schedule AS ENUM ('otc', 'rx');

-- At most one profile per product. A product without a row has an empty profile
-- (version 0 to the API).
CREATE TABLE product_profiles (
    organization_id         uuid             NOT NULL,
    product_id              uuid             NOT NULL,
    category_id             uuid,
    schedule                product_schedule,
    ppb_registration_number text
        CHECK (ppb_registration_number IS NULL
               OR (length(ppb_registration_number) BETWEEN 1 AND 50
                   AND ppb_registration_number = btrim(ppb_registration_number))),
    storage_instructions    text
        CHECK (storage_instructions IS NULL
               OR (length(storage_instructions) BETWEEN 1 AND 500
                   AND storage_instructions = btrim(storage_instructions))),
    cold_chain              boolean          NOT NULL DEFAULT false,
    version                 integer          NOT NULL CHECK (version > 0),
    updated_by              uuid             NOT NULL REFERENCES users (id),
    updated_at              timestamptz      NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, product_id),
    FOREIGN KEY (organization_id, product_id) REFERENCES products (organization_id, id),
    FOREIGN KEY (organization_id, category_id) REFERENCES product_categories (organization_id, id)
);

CREATE INDEX product_profiles_category_idx ON product_profiles (organization_id, category_id);
