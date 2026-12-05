-- Products module, phase 1 (product owner, 2026-12-05): reorder rules.
--
-- Per SKU per branch, the level at which to reorder and the most to hold, in the SKU's
-- base unit (whole units, like every stock quantity). Read with `inventory.stock.read` at
-- the branch; kept with the new branch-scoped `inventory.rules.manage`, held by the head of
-- branch and the director. The super administrator receives it through the trigger of
-- migration 20261205000001.

INSERT INTO permissions (code, scope, description) VALUES
    ('inventory.rules.manage', 'branch', 'Set and remove reorder levels and maximum stock per SKU at a branch');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('branch_manager', 'inventory.rules.manage'),
    ('director', 'inventory.rules.manage');

CREATE TABLE reorder_rules (
    organization_id uuid        NOT NULL,
    branch_id       uuid        NOT NULL,
    sku_id          uuid        NOT NULL,
    -- Stock at or below this (available, base units) is below the reorder level.
    reorder_at      bigint      NOT NULL CHECK (reorder_at >= 0),
    max_quantity    bigint      NOT NULL CHECK (max_quantity <= 1000000000000),
    version         integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by      uuid        NOT NULL REFERENCES users (id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_by      uuid        NOT NULL REFERENCES users (id),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, branch_id, sku_id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, sku_id) REFERENCES skus (organization_id, id),
    CONSTRAINT reorder_rules_max_above_level CHECK (max_quantity > reorder_at)
);

CREATE INDEX reorder_rules_sku_idx ON reorder_rules (organization_id, sku_id);
