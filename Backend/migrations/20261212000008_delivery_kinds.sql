-- Sales slice 3 phase 2 (plan `sales-delivery`): the order statuses after picking and the
-- posting that puts picked stock back on the shelf. In a file of their own: a new enum value
-- is usable only once this transaction commits.
--
-- pick_return  within a site: picked stock from DISPATCH staging back to the store location it
--              was picked from (available; expired when the batch has expired), when a picked
--              order or line is cancelled before dispatch

ALTER TYPE posting_kind ADD VALUE 'pick_return';

ALTER TYPE sales_order_status ADD VALUE 'packed' AFTER 'picking';
ALTER TYPE sales_order_status ADD VALUE 'dispatched' AFTER 'packed';
ALTER TYPE sales_order_status ADD VALUE 'partly_delivered' AFTER 'dispatched';
ALTER TYPE sales_order_status ADD VALUE 'delivered' AFTER 'partly_delivered';
