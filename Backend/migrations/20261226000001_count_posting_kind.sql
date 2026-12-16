-- Stock take (plan `stock-take`, ADR 0018): the ledger's count posting kind. In a file of its
-- own: a new enum value is usable only once this transaction commits.
--
-- count  within a site: an approved stock count's variances, any sign, any bucket, outside
--        transit and dispatch staging; never reversed (a wrong count is fixed by a new count)

ALTER TYPE posting_kind ADD VALUE 'count';
