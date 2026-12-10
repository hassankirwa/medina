-- Finance phase 8.1 (plan `finance`, rules 1-2): the system status path and hold history.
--
-- * `customers.status_source` says who set the current status: a person (the customer screens)
--   or the finance credit rules (`service:credit-rules`, through the Customers command
--   `apply_credit_rule_status`; finance never writes `customers` itself, BD-56). The rules hold
--   only Active customers and release only the holds they placed; a block or a person's hold
--   is never touched.
-- * `customer_status_changes` keeps every status change, by a person or by the rules, with its
--   reason (and, for the rules, the facts behind it). Append-only.

CREATE TYPE customer_status_source AS ENUM ('person', 'credit_rule');

ALTER TABLE customers
    ADD COLUMN status_source customer_status_source NOT NULL DEFAULT 'person';

CREATE TABLE customer_status_changes (
    id              uuid                   PRIMARY KEY,
    organization_id uuid                   NOT NULL,
    customer_id     uuid                   NOT NULL,
    from_status     customer_status        NOT NULL,
    to_status       customer_status        NOT NULL,
    -- Who had set the status this change replaces.
    from_source     customer_status_source NOT NULL,
    source          customer_status_source NOT NULL,
    reason          text                   NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    -- The rules' findings (rule, invoice or cheque, days, amounts); null for a person.
    facts           jsonb,
    -- The person; null when the rules changed it.
    changed_by      uuid                   REFERENCES users (id),
    -- The service's label (`service:credit-rules`); null for a person.
    actor_label     text                   CHECK (actor_label IS NULL OR length(btrim(actor_label)) BETWEEN 1 AND 100),
    changed_at      timestamptz            NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    CONSTRAINT customer_status_changes_moves CHECK (from_status <> to_status),
    CONSTRAINT customer_status_changes_actor CHECK (
        CASE source
            WHEN 'person' THEN changed_by IS NOT NULL AND actor_label IS NULL AND facts IS NULL
            ELSE changed_by IS NULL AND actor_label IS NOT NULL
        END),
    -- The rules only hold an active customer or release their own hold.
    CONSTRAINT customer_status_changes_rules CHECK (
        source <> 'credit_rule'
        OR (from_status = 'active' AND to_status = 'on_hold')
        OR (from_status = 'on_hold' AND to_status = 'active' AND from_source = 'credit_rule'))
);

CREATE INDEX customer_status_changes_customer_idx
    ON customer_status_changes (organization_id, customer_id, changed_at DESC, id DESC);
CREATE TRIGGER customer_status_changes_no_delete BEFORE DELETE ON customer_status_changes
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER customer_status_changes_no_update BEFORE UPDATE ON customer_status_changes
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
