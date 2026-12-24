-- Warehouse plan Phase 2: zones, bins and old codes (plan sections 6 and 10).
--
-- * `locations` gains the bin fields. `location_type` and its values stay as they are; every
--   location now also has a `zone_type`. Locations from before Phase 2 are backfilled as
--   `unsorted` (stores, the main warehouse), `transfer` (transit) or `dispatch`, with no hall,
--   zone or bin parts: their stock does not move. A count and ledger moves find its real bins
--   later (plan 14.7).
-- * A bin's parts must agree with its code (`H2-BULK-A03-2B`, `NBO-PICK-A01-1A`); codes are
--   never renamed (no update path exists) and a used bin is retired with `active = false`.
-- * `location_code_aliases` lets an old label find the bin that replaced it. An alias never
--   shadows a live location's code; it may repeat a retired one's.
-- * Two branch permissions (plan 13): generating and retiring bins, and printing labels.

INSERT INTO permissions (code, scope, description) VALUES
    ('warehouse.bins.manage', 'branch',
     'Generate the site''s bins, retire bins and map old location codes to new bins'),
    ('warehouse.labels.print', 'branch',
     'Print the site''s bin labels, aisle signs and zone signs');

-- Plan 13, "Generate bins, print labels": admin yes, supervisor (head of branch, also of the
-- main warehouse) yes for its own site, warehouse and branch staff print. The super
-- administrator receives both through the trigger of migration 20261205000001.
INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('system_admin', 'warehouse.bins.manage'),
    ('system_admin', 'warehouse.labels.print'),
    ('branch_manager', 'warehouse.bins.manage'),
    ('branch_manager', 'warehouse.labels.print'),
    ('warehouse_operator', 'warehouse.labels.print'),
    ('branch_operator', 'warehouse.labels.print');

ALTER TABLE locations
    ADD COLUMN zone_type     text,
    ADD COLUMN hall          smallint CHECK (hall IS NULL OR hall BETWEEN 1 AND 9),
    ADD COLUMN zone_code     text     CHECK (zone_code IS NULL OR zone_code ~ '^[A-Z]{4}$'),
    ADD COLUMN aisle         text     CHECK (aisle IS NULL OR aisle ~ '^[A-HJ-NP-Z]$'),
    ADD COLUMN bay           smallint CHECK (bay IS NULL OR bay BETWEEN 1 AND 99),
    ADD COLUMN level         smallint CHECK (level IS NULL OR level BETWEEN 1 AND 9),
    ADD COLUMN position      text     CHECK (position IS NULL OR position ~ '^[A-HJ-NP-Z]$'),
    ADD COLUMN pick_sequence integer  CHECK (pick_sequence IS NULL OR pick_sequence > 0),
    ADD COLUMN max_units     integer  CHECK (max_units IS NULL OR max_units > 0),
    ADD COLUMN single_sku    boolean  NOT NULL DEFAULT false;

-- Backfill, then tighten (plan 10: add first, backfill, then tighten).
UPDATE locations SET zone_type = CASE location_type::text
    WHEN 'transit' THEN 'transfer'
    WHEN 'dispatch' THEN 'dispatch'
    ELSE 'unsorted'
END;

-- Locations made the old way (stores, transit and dispatch spots made on first use) get their
-- zone type from their location type, so no existing insert has to change.
CREATE FUNCTION locations_default_zone_type() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.zone_type IS NULL THEN
        NEW.zone_type := CASE NEW.location_type::text
            WHEN 'transit' THEN 'transfer'
            WHEN 'dispatch' THEN 'dispatch'
            ELSE 'unsorted'
        END;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER locations_default_zone_type BEFORE INSERT ON locations
    FOR EACH ROW EXECUTE FUNCTION locations_default_zone_type();

ALTER TABLE locations
    ALTER COLUMN zone_type SET NOT NULL,
    ADD CONSTRAINT locations_zone_type_check CHECK (zone_type IN (
        'receiving', 'quarantine', 'cold', 'staging', 'hold', 'returns', 'blocked',
        'dispatch', 'bulk', 'transfer', 'pick', 'controlled', 'packing', 'unsorted')),
    -- A bin has all its parts or none.
    ADD CONSTRAINT locations_bin_parts_together CHECK (
        (zone_code IS NULL AND aisle IS NULL AND bay IS NULL AND level IS NULL AND position IS NULL)
        OR (zone_code IS NOT NULL AND aisle IS NOT NULL AND bay IS NOT NULL
            AND level IS NOT NULL AND position IS NOT NULL)),
    -- A bin's code is its parts, in the plan's format (section 6), at most 15 characters.
    ADD CONSTRAINT locations_bin_code_matches CHECK (
        zone_code IS NULL
        OR (code = concat_ws('-',
                CASE WHEN hall IS NULL THEN split_part(code, '-', 1) ELSE 'H' || hall END,
                zone_code,
                aisle || lpad(bay::text, 2, '0'),
                level::text || position)
            AND code ~ '^(H[1-9]|[A-Z]{3})-[A-Z]{4}-[A-HJ-NP-Z][0-9]{2}-[1-9][A-HJ-NP-Z]$'
            AND (hall IS NOT NULL) = (code ~ '^H[1-9]-'))),
    ADD CONSTRAINT locations_bin_is_bin CHECK (zone_code IS NULL OR location_type = 'bin'),
    ADD CONSTRAINT locations_unsorted_has_no_bin CHECK (zone_type <> 'unsorted' OR zone_code IS NULL);

-- Lists of a site's zones and bins, in walking order.
CREATE INDEX locations_bins_idx
    ON locations (organization_id, branch_id, zone_code, pick_sequence)
    WHERE zone_code IS NOT NULL;

-- A bin code is checked once, when the bin is made: the code itself never changes (there is
-- no update path for it), but guard against one anyway, since old labels carry it.
CREATE FUNCTION locations_code_is_permanent() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.code <> OLD.code THEN
        RAISE EXCEPTION 'location codes never change: retire the location instead'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'locations_code_permanent';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER locations_code_is_permanent BEFORE UPDATE OF code ON locations
    FOR EACH ROW EXECUTE FUNCTION locations_code_is_permanent();

CREATE TABLE location_code_aliases (
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    -- The old code as printed on the old label.
    alias           text        NOT NULL CHECK (alias ~ '^[A-Z0-9][A-Z0-9_.-]{0,39}$'),
    location_id     uuid        NOT NULL,
    reason          text        NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 1000),
    created_by      uuid        REFERENCES users (id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, alias),
    FOREIGN KEY (organization_id, location_id) REFERENCES locations (organization_id, id)
);

CREATE INDEX location_code_aliases_location_idx
    ON location_code_aliases (organization_id, location_id);

-- An alias is history: an old label may still be out there.
CREATE TRIGGER location_code_aliases_no_change BEFORE UPDATE OR DELETE ON location_code_aliases
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- An alias never hides a live location: scanning that code must find that location.
CREATE FUNCTION location_code_aliases_not_live() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM locations
        WHERE organization_id = NEW.organization_id AND code = NEW.alias AND active
    ) THEN
        RAISE EXCEPTION 'alias % is the code of an active location', NEW.alias
            USING ERRCODE = 'check_violation', CONSTRAINT = 'location_code_aliases_not_live';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER location_code_aliases_not_live BEFORE INSERT ON location_code_aliases
    FOR EACH ROW EXECUTE FUNCTION location_code_aliases_not_live();
