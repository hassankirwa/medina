-- Sales slice 3 (plan `sales-delivery`, decision G1): the ledger's fulfilment kinds, the
-- dispatch staging location type and the order's picking status. In a file of their own: a
-- new enum value is usable only once this transaction commits.
--
-- sales_pick       within a site: available stock from the shelf into the site's DISPATCH
--                  staging location (the order's reservation is consumed first)
-- sales_dispatch   within a site: staging into the site's transit location (on the truck)
-- sales_delivery   the delivered quantity leaves the ledger from transit (an issue)
-- delivery_return  within a site: what came back from transit, to staging (available) or to
--                  a store location in quarantine or damaged

ALTER TYPE posting_kind ADD VALUE 'sales_pick';
ALTER TYPE posting_kind ADD VALUE 'sales_dispatch';
ALTER TYPE posting_kind ADD VALUE 'sales_delivery';
ALTER TYPE posting_kind ADD VALUE 'delivery_return';

ALTER TYPE location_type ADD VALUE 'dispatch';

ALTER TYPE sales_order_status ADD VALUE 'picking' AFTER 'confirmed';
