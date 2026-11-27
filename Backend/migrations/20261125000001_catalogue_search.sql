-- Increment 2c (reduced, for the 5 Dec prototype): find approved products by name, generic
-- name, brand or ATC code. Exact and prefix matches only; nothing fuzzy is ever offered as
-- a match.

-- One WHO ATC code per medicine product (levels 2 to 5: J01, J01C, J01CA, J01CA04), as
-- the source gave it. A search aid, not part of the product's identity.
ALTER TABLE products ADD COLUMN atc_code text
    CONSTRAINT products_atc_code CHECK (atc_code ~ '^[A-Z][0-9]{2}([A-Z]([A-Z]([0-9]{2})?)?)?$');
ALTER TABLE products ADD CONSTRAINT products_atc_for_medicines
    CHECK (atc_code IS NULL OR product_kind = 'medicine');

-- Search form of a text: lower case, anything but letters and digits as one space,
-- trimmed ("Co-Trimoxazole 480MG" → "co trimoxazole 480mg"). Search queries are put
-- through the same function, so a query and the text it is compared with always agree.
CREATE FUNCTION catalogue_search_text(raw text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    RETURN btrim(regexp_replace(lower(raw), '[^[:alnum:]]+', ' ', 'g'));

-- A prefix match that never splits a number: "amoxicillin 500" starts "amoxicillin 500mg"
-- but not "amoxicillin 5000mg".
CREATE FUNCTION catalogue_search_prefix(txt text, query text) RETURNS boolean
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    RETURN starts_with(txt, query)
        AND (query !~ '[0-9]$' OR substr(txt, length(query) + 1, 1) !~ '[0-9]');

-- Kept by the database itself, so every write (drafts, edits, imports) keeps them current.
ALTER TABLE products
    ADD COLUMN search_label text
        GENERATED ALWAYS AS (catalogue_search_text(display_label)) STORED,
    ADD COLUMN search_original text
        GENERATED ALWAYS AS (catalogue_search_text(original_label)) STORED;
ALTER TABLE ingredients ADD COLUMN search_name text
    GENERATED ALWAYS AS (catalogue_search_text(name)) STORED;
ALTER TABLE brands ADD COLUMN search_name text
    GENERATED ALWAYS AS (catalogue_search_text(name)) STORED;

-- Exact and prefix lookups over approved records.
CREATE INDEX products_search_label_idx
    ON products (organization_id, search_label text_pattern_ops) WHERE status = 'approved';
CREATE INDEX products_search_original_idx
    ON products (organization_id, search_original text_pattern_ops) WHERE status = 'approved';
CREATE INDEX products_atc_code_idx
    ON products (organization_id, atc_code text_pattern_ops) WHERE status = 'approved';
CREATE INDEX ingredients_search_name_idx
    ON ingredients (organization_id, search_name text_pattern_ops) WHERE status = 'approved';
CREATE INDEX brands_search_name_idx
    ON brands (organization_id, search_name text_pattern_ops) WHERE status = 'approved';
