-- BD-58 (plan `sales-orders`, step 5.1): plain documents and retail outlets.
--
-- * `customers.document_style`: branded (default) or plain. Plain quotations, order
--   confirmations, share texts and (slice 3) delivery notes carry no Medina name, logo,
--   address or contacts. Set by staff with `customers.manage`; audited with the customer.
-- * `customer_type` gains `retail_outlet`: a shop without a pharmacy licence. It needs a home
--   branch like a pharmacy, has no licence block, and may only buy products flagged
--   `general_sale`.
-- * `product_profiles.general_sale`: the product may be sold to outlets without a pharmacy
--   licence. Edited with the rest of the profile (`catalogue.draft`, versioned, audited).
--
-- Invoices are not affected (BD-58 (3) is open; decided with Finance).

ALTER TYPE customer_type ADD VALUE IF NOT EXISTS 'retail_outlet';

CREATE TYPE customer_document_style AS ENUM ('branded', 'plain');

ALTER TABLE customers
    ADD COLUMN document_style customer_document_style NOT NULL DEFAULT 'branded';

ALTER TABLE product_profiles
    ADD COLUMN general_sale boolean NOT NULL DEFAULT false;
