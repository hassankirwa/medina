-- Purchase order documents, phase B (plan purchase-order-documents): an order sent over
-- WhatsApp (the PDF attached by hand) is recorded as issued by `whatsapp`. Existing rows keep
-- their method.
ALTER TABLE purchase_orders DROP CONSTRAINT purchase_orders_issue_method_check;
ALTER TABLE purchase_orders ADD CONSTRAINT purchase_orders_issue_method_check
    CHECK (issue_method IN ('email', 'phone', 'whatsapp', 'in_person', 'portal', 'other'));
