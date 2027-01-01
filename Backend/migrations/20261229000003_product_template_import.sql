-- Products from the client's filled-in Excel template (ADR 0011): one row becomes a brand, a
-- product, a stock item and its pack size, then is linked to its main supplier.

-- ADD VALUE commits with the migration; nothing here uses the new values.
ALTER TYPE import_kind ADD VALUE 'product_template';
ALTER TYPE import_step_kind ADD VALUE 'link';

-- The template counts these two as pieces; the first unit list left them out.
CREATE OR REPLACE FUNCTION seed_inventory_units(org uuid) RETURNS void LANGUAGE sql AS $$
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
        (org, 'piece', 'Piece', true),
        (org, 'suppository', 'Suppository', true),
        (org, 'pessary', 'Pessary', true)
    ON CONFLICT DO NOTHING;
$$;

SELECT seed_inventory_units(id) FROM organizations;
