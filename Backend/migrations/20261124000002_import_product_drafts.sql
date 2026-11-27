-- Increment 2d.R4b: product drafts from a product list (ADR 0011 decision 6).
--
-- A medicine row becomes up to three kinds of record: its ingredients, its formulation and
-- its product. A combination row has several ingredients, so a row may name several
-- records of one kind; `position` is the ingredient's place in the row's generic name
-- (1 for every other kind).

ALTER TABLE import_row_records
    ADD COLUMN position smallint NOT NULL DEFAULT 1 CHECK (position BETWEEN 1 AND 20);

ALTER TABLE import_row_records DROP CONSTRAINT import_row_records_pkey;
ALTER TABLE import_row_records ADD PRIMARY KEY (run_id, row_number, entity, position);
