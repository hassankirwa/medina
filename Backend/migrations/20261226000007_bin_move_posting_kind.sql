-- Warehouse plan Phase 3: the ledger's bin move posting kind. In a file of its own: a new enum
-- value is usable only once this transaction commits.
--
-- bin_move  within a site: stock of one SKU, batch and status taken from one location and put
--           in another (a scanned move between bins), outside transit and dispatch staging
ALTER TYPE posting_kind ADD VALUE 'bin_move';
