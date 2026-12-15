-- Sales module, unified (plan `sales-module-unified`, Backend 1-4): where an order came from,
-- the files it came with, and delivery changed after confirmation.
--
-- * Provenance: who received the order (an email, a WhatsApp message), the salesperson it is
--   credited to (the maker when not given), the customer's own PO number and the email subject.
--   `source_reference` stays (the message reference, the caller's phone). Like the rest of the
--   header they are written while the order is a draft.
-- * Attachments: the customer's PO, a photo of a WhatsApp request; PDF, PNG, JPEG or WebP, up
--   to 10 MiB each, at most 10 per order (the store checks the count under the order's lock).
--   Kept in the database (no object store yet), never changed or deleted.
-- * Delivery after confirmation: fulfilment, the delivery address snapshot and the requested
--   date may change while the order is awaiting approval, confirmed, being picked or packed,
--   and is not waiting on a delivery run; anything else on a confirmed order stays frozen.

ALTER TABLE sales_orders
    ADD COLUMN received_by    uuid REFERENCES users (id),
    -- NULL on orders written before this column: their maker is the salesperson.
    ADD COLUMN salesperson_id uuid REFERENCES users (id),
    ADD COLUMN customer_po    text CHECK (customer_po IS NULL
                                          OR length(btrim(customer_po)) BETWEEN 1 AND 100),
    ADD COLUMN source_subject text CHECK (source_subject IS NULL
                                          OR length(btrim(source_subject)) BETWEEN 1 AND 200);

COMMENT ON COLUMN sales_orders.salesperson_id IS
    'The person the sale is credited to; NULL (orders before 2026-12-25) reads as created_by.';

CREATE INDEX sales_orders_salesperson_idx
    ON sales_orders (organization_id, (COALESCE(salesperson_id, created_by)));

CREATE OR REPLACE FUNCTION guard_sales_order() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'cancelled' THEN
        RAISE EXCEPTION 'a cancelled order never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF (NEW.organization_id, NEW.number, NEW.customer_id, NEW.created_by, NEW.created_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.number, OLD.customer_id, OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'an order''s number, customer and maker never change'
            USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status <> 'draft' AND NEW.status <> 'draft'
       AND (NEW.site_id, NEW.channel, NEW.source_reference, NEW.note, NEW.received_by,
            NEW.salesperson_id, NEW.customer_po, NEW.source_subject)
           IS DISTINCT FROM
           (OLD.site_id, OLD.channel, OLD.source_reference, OLD.note, OLD.received_by,
            OLD.salesperson_id, OLD.customer_po, OLD.source_subject) THEN
        RAISE EXCEPTION 'an order is edited only as a draft' USING ERRCODE = 'check_violation';
    END IF;
    -- Delivery may change after confirmation until the order waits on a delivery run.
    IF OLD.status <> 'draft' AND NEW.status <> 'draft'
       AND (NEW.fulfilment, NEW.delivery_label, NEW.delivery_address, NEW.delivery_town,
            NEW.delivery_route_id, NEW.requested_delivery_on)
           IS DISTINCT FROM
           (OLD.fulfilment, OLD.delivery_label, OLD.delivery_address, OLD.delivery_town,
            OLD.delivery_route_id, OLD.requested_delivery_on)
       AND (NEW.status <> OLD.status
            OR OLD.status NOT IN ('awaiting_approval', 'confirmed', 'picking', 'packed')
            OR EXISTS (SELECT 1 FROM delivery_run_stops s
                       WHERE s.order_id = OLD.id AND s.status = 'pending')) THEN
        RAISE EXCEPTION 'an order''s delivery changes only before it is on a delivery run'
            USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.status <> OLD.status AND (OLD.status, NEW.status) NOT IN (
        ('draft', 'awaiting_approval'), ('draft', 'confirmed'), ('draft', 'cancelled'),
        ('awaiting_approval', 'confirmed'), ('awaiting_approval', 'draft'),
        ('awaiting_approval', 'cancelled'))
       AND NOT (OLD.status IN ('confirmed', 'picking', 'packed', 'dispatched', 'partly_delivered')
                AND NEW.status IN ('confirmed', 'picking', 'packed', 'dispatched',
                                   'partly_delivered', 'delivered', 'cancelled')) THEN
        RAISE EXCEPTION 'an order does not go from % to %', OLD.status, NEW.status
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TABLE sales_order_attachments (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    order_id        uuid        NOT NULL,
    file_name       text        NOT NULL CHECK (length(btrim(file_name)) BETWEEN 1 AND 200),
    content_type    text        NOT NULL CHECK (content_type IN ('application/pdf', 'image/jpeg',
                                                                 'image/png', 'image/webp')),
    size_bytes      integer     NOT NULL CHECK (size_bytes BETWEEN 1 AND 10485760),
    sha256          text        NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    content         bytea       NOT NULL,
    uploaded_by     uuid        NOT NULL REFERENCES users (id),
    uploaded_at     timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    CONSTRAINT sales_order_attachments_size CHECK (octet_length(content) = size_bytes)
);

CREATE INDEX sales_order_attachments_order_idx
    ON sales_order_attachments (order_id, uploaded_at);
-- The same file twice on one order is refused (a retried upload stores nothing new).
CREATE UNIQUE INDEX sales_order_attachments_same_file
    ON sales_order_attachments (order_id, sha256);

CREATE TRIGGER sales_order_attachments_no_update BEFORE UPDATE OR DELETE ON sales_order_attachments
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER sales_order_attachments_no_truncate BEFORE TRUNCATE ON sales_order_attachments
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- The order's calls (the order view lists the calls that took it).
CREATE INDEX IF NOT EXISTS sales_calls_order_idx ON sales_calls (organization_id, order_id)
    WHERE order_id IS NOT NULL;
-- The order's audit trail, in write order (event history).
CREATE INDEX IF NOT EXISTS audit_events_object_seq_idx
    ON audit_events (organization_id, object_type, object_id, seq);
