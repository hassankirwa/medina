-- Purchase order documents, phase C (plan purchase-order-documents): Medina emails an approved
-- order to the supplier over SMTP with its PDF attached. Every attempt is kept, sent or
-- failed, with who sent it; the log is never changed or deleted. Sending does not change the
-- order: staff still record it as sent.

CREATE TABLE purchase_order_emails (
    id                  uuid        PRIMARY KEY,
    organization_id     uuid        NOT NULL REFERENCES organizations (id),
    purchase_order_id   uuid        NOT NULL,
    to_addresses        text[]      NOT NULL
                                    CHECK (cardinality(to_addresses) BETWEEN 1 AND 10
                                           AND array_position(to_addresses, NULL) IS NULL),
    cc_addresses        text[]      NOT NULL DEFAULT '{}'
                                    CHECK (cardinality(cc_addresses) <= 10
                                           AND array_position(cc_addresses, NULL) IS NULL),
    subject             text        NOT NULL CHECK (char_length(btrim(subject)) BETWEEN 1 AND 200),
    body                text        NOT NULL CHECK (char_length(btrim(body)) BETWEEN 1 AND 5000),
    attachment_filename text        NOT NULL CHECK (char_length(attachment_filename) BETWEEN 1 AND 100),
    attachment_bytes    integer     NOT NULL CHECK (attachment_bytes >= 0),
    status              text        NOT NULL CHECK (status IN ('sent', 'failed')),
    -- The mail server's reason, shown to staff; only on a failure.
    error               text        CHECK (error IS NULL OR char_length(error) BETWEEN 1 AND 500),
    -- The Message-ID the email went out with; only when sent.
    message_id          text        CHECK (message_id IS NULL OR char_length(message_id) <= 300),
    sent_by             uuid        NOT NULL REFERENCES users (id),
    sent_at             timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, purchase_order_id)
        REFERENCES purchase_orders (organization_id, id),
    CONSTRAINT purchase_order_emails_outcome CHECK (
        (status = 'sent' AND error IS NULL AND message_id IS NOT NULL)
        OR (status = 'failed' AND error IS NOT NULL AND message_id IS NULL))
);

CREATE INDEX purchase_order_emails_by_order
    ON purchase_order_emails (organization_id, purchase_order_id, sent_at DESC);

CREATE TRIGGER purchase_order_emails_no_update BEFORE UPDATE ON purchase_order_emails
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER purchase_order_emails_no_delete BEFORE DELETE ON purchase_order_emails
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
