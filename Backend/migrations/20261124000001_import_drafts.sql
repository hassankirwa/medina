-- Increment 2d.R4a: the legacy manufacturer list, and which catalogue record each imported
-- row became (ADR 0011 decision 6).

ALTER TYPE import_kind ADD VALUE 'manufacturer_list';

-- Counts from drafting: records drafted, rows linked to an existing record, rows left.
ALTER TABLE import_runs ADD COLUMN draft_summary jsonb
    CHECK (draft_summary IS NULL OR jsonb_typeof(draft_summary) = 'object');

-- The record an imported row became: a new draft, or an existing record it was linked to
-- (same legacy code imported before, or same name already in the catalogue). Provenance:
-- written once, never changed.
CREATE TABLE import_row_records (
    organization_id uuid             NOT NULL,
    run_id          uuid             NOT NULL,
    row_number      integer          NOT NULL,
    entity          catalogue_entity NOT NULL,
    record_id       uuid             NOT NULL,
    -- The legacy system's code for the record, if the source has one.
    legacy_code     text             CHECK (legacy_code IS NULL
                                            OR length(legacy_code) BETWEEN 1 AND 64),
    -- false: drafted from this row; true: the row matched a record that already existed.
    linked_existing boolean          NOT NULL,
    created_at      timestamptz      NOT NULL DEFAULT now(),
    PRIMARY KEY (run_id, row_number, entity),
    FOREIGN KEY (run_id, row_number) REFERENCES import_rows (run_id, row_number),
    FOREIGN KEY (organization_id, run_id) REFERENCES import_runs (organization_id, id)
);

-- A legacy code names one record per kind: a later file with the same code links to it.
-- Matched case-insensitively, as the parser compares codes.
CREATE UNIQUE INDEX import_row_records_legacy_code
    ON import_row_records (organization_id, entity, lower(legacy_code))
    WHERE legacy_code IS NOT NULL AND NOT linked_existing;

CREATE INDEX import_row_records_record ON import_row_records (organization_id, entity, record_id);

CREATE FUNCTION guard_import_row_records() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'import row records are append-only'
        USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'import_row_records_append_only';
END;
$$;

CREATE TRIGGER import_row_records_append_only BEFORE UPDATE OR DELETE ON import_row_records
    FOR EACH ROW EXECUTE FUNCTION guard_import_row_records();
