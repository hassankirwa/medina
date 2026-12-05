-- Indexes for the Products phase-1 reads (review of 2026-12-05).
--
-- GET /products and /products/overview aggregate stock_balances by organization and the
-- caller's branches; the primary key leads with location and stock_balances_sku_idx with
-- the SKU, so neither serves `organization_id = $1 AND branch_id = ANY($2)`.
CREATE INDEX stock_balances_branch_idx
    ON stock_balances (organization_id, branch_id, sku_id)
    WHERE quantity > 0;

-- The catalogue list filters by status and pages by (display_label, id).
CREATE INDEX products_status_label_idx
    ON products (organization_id, status, display_label, id);
