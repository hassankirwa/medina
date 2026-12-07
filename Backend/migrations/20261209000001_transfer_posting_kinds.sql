-- Stock transfers (ADR 0014; plan `branch-pricing` phase 3): the ledger's new posting kinds.
-- In a file of their own: a new enum value is usable only once this transaction commits.
--
-- transfer_dispatch  at the sender: available stock moves into the sender's transit location
-- transit_release    at the sender, on receipt: stock leaves the sender's transit
-- transfer_receipt   at the receiver, on receipt: stock arrives, available or damaged

ALTER TYPE posting_kind ADD VALUE 'transfer_dispatch';
ALTER TYPE posting_kind ADD VALUE 'transit_release';
ALTER TYPE posting_kind ADD VALUE 'transfer_receipt';
