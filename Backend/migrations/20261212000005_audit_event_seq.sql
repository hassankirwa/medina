-- Insertion order for audit events.
--
-- `occurred_at` is the transaction's start time from the database clock. It is not a reliable
-- ordering key: events written in one transaction share it, and the clock of a database running
-- in a virtual machine can step backwards when the host is busy, so an event can carry an
-- earlier time than the one written before it. The v7 id only breaks ties within a millisecond.
-- `seq` is assigned at insert from a sequence, so it always follows the order events were written.
ALTER TABLE audit_events ADD COLUMN seq bigint GENERATED ALWAYS AS IDENTITY;

COMMENT ON COLUMN audit_events.seq IS
    'Insertion order. Use it, not occurred_at, to order events of one object.';
