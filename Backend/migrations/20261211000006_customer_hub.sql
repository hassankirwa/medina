-- Customers hub, slice H1 (plan `customer-hub`; BD-56): licence expiry, contacts at scale with
-- statement and invoice flags, and customer documents.

-- The pharmacy board licence is valid through this day. The customer page warns 30 days
-- ahead; confirming an order after it is blocked unless a head of branch overrides it with a
-- reason (enforced once sales orders exist).
ALTER TABLE customers ADD COLUMN ppb_licence_expires_on date;
CREATE INDEX customers_licence_expiry_idx
    ON customers (organization_id, ppb_licence_expires_on)
    WHERE ppb_licence_expires_on IS NOT NULL;

-- A chain or hospital has many people to call: up to 200 contacts a customer.
ALTER TABLE customer_contacts DROP CONSTRAINT customer_contacts_position_check;
ALTER TABLE customer_contacts ADD CONSTRAINT customer_contacts_position_check
    CHECK (position BETWEEN 1 AND 200);

-- Who receives statements and invoices (by email or WhatsApp, once finance sends them).
ALTER TABLE customer_contacts
    ADD COLUMN receives_statements boolean NOT NULL DEFAULT false,
    ADD COLUMN receives_invoices   boolean NOT NULL DEFAULT false;

-- Today's primary accounts contact is the one finance writes to.
UPDATE customer_contacts SET receives_statements = true, receives_invoices = true
 WHERE purpose = 'accounts' AND is_primary;

CREATE TYPE customer_document_kind AS ENUM ('licence', 'agreement_scan', 'other');

-- Scans kept with the customer: a licence, a signed agreement. Stored in the database (no file
-- store exists yet), at most 10 MiB, PDF, JPEG or PNG. Removed only by the uploader or a
-- super administrator; the audit event keeps who removed what.
CREATE TABLE customer_documents (
    id              uuid                   PRIMARY KEY,
    organization_id uuid                   NOT NULL,
    customer_id     uuid                   NOT NULL,
    kind            customer_document_kind NOT NULL,
    file_name       text                   NOT NULL CHECK (length(btrim(file_name)) BETWEEN 1 AND 200),
    content_type    text                   NOT NULL
        CHECK (content_type IN ('application/pdf', 'image/jpeg', 'image/png')),
    size_bytes      integer                NOT NULL CHECK (size_bytes BETWEEN 1 AND 10485760),
    sha256          text                   NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    note            text                   CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 500),
    content         bytea                  NOT NULL,
    uploaded_by     uuid                   NOT NULL REFERENCES users (id),
    uploaded_at     timestamptz            NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    CONSTRAINT customer_documents_size CHECK (octet_length(content) = size_bytes)
);

CREATE INDEX customer_documents_customer_idx
    ON customer_documents (organization_id, customer_id, uploaded_at DESC);
-- The same file twice on one customer is refused (a retried upload stores nothing new).
CREATE UNIQUE INDEX customer_documents_same_file
    ON customer_documents (customer_id, sha256);
