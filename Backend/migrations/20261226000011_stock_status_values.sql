-- Warehouse plan Phase 4 (D19, plan section 8): the stock statuses that are buckets. New enum
-- values are committed in their own migration before anything uses them.
--
-- * `on_hold`: held for a QA decision. The existing `damaged` stays and is shown as
--   "On hold: damaged" (no rename of UAT data).
-- * `returned`, `rejected`, `recalled`, `suspected_fake`: never reservable; out only by
--   destruction or return to the supplier.
-- * A quality decision may now reject received stock outright.

ALTER TYPE stock_bucket ADD VALUE 'on_hold';
ALTER TYPE stock_bucket ADD VALUE 'returned';
ALTER TYPE stock_bucket ADD VALUE 'rejected';
ALTER TYPE stock_bucket ADD VALUE 'recalled';
ALTER TYPE stock_bucket ADD VALUE 'suspected_fake';

ALTER TYPE quality_outcome ADD VALUE 'reject';
