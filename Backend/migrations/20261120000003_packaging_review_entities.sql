-- Increment 2b.3: review rows and audit events for units, barcodes and aliases.
--
-- Each is its own reviewed record (ADR 0010 §1), so catalogue_reviews names them. The
-- domain enum `CatalogueEntity` lists the same values (tests/e2e catalogue_schema.rs).
-- ADD VALUE commits with the migration; nothing here uses the new values.

ALTER TYPE catalogue_entity ADD VALUE 'sku_uom';
ALTER TYPE catalogue_entity ADD VALUE 'barcode';
ALTER TYPE catalogue_entity ADD VALUE 'alias';
