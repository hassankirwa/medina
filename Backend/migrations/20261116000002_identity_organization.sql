-- Increment 1: organization structure, identity, access and the audit/idempotency foundation.
-- Authentication is delegated to Keycloak (ADR 0004). This schema owns authorization:
-- who belongs to which organization, what they may do (roles -> permissions) and
-- where they may do it (branch grants), granted separately per PRD §4.

-- ---------------------------------------------------------------------------
-- Organization structure
-- ---------------------------------------------------------------------------

CREATE TABLE organizations (
    id          uuid        PRIMARY KEY,
    code        text        NOT NULL UNIQUE CHECK (code ~ '^[A-Z0-9][A-Z0-9_-]{0,19}$'),
    name        text        NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    active      boolean     NOT NULL DEFAULT true,
    version     integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TYPE branch_kind AS ENUM ('main_warehouse', 'branch');

CREATE TABLE branches (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    code            text        NOT NULL CHECK (code ~ '^[A-Z0-9][A-Z0-9_-]{0,19}$'),
    name            text        NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    kind            branch_kind NOT NULL,
    -- IANA zone used for business-day boundaries. Validated against pg_timezone_names on write.
    timezone        text        NOT NULL DEFAULT 'Africa/Nairobi',
    active          boolean     NOT NULL DEFAULT true,
    version         integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, code),
    -- Target for composite foreign keys that keep references inside one organization.
    UNIQUE (organization_id, id)
);

-- Medina has exactly one main warehouse; procurement is consolidated there.
CREATE UNIQUE INDEX branches_one_main_warehouse
    ON branches (organization_id) WHERE kind = 'main_warehouse';

CREATE TYPE location_type AS ENUM ('warehouse', 'store', 'bin', 'transit');

CREATE TABLE locations (
    id                 uuid          PRIMARY KEY,
    organization_id    uuid          NOT NULL REFERENCES organizations (id),
    branch_id          uuid          NOT NULL,
    parent_location_id uuid,
    code               text          NOT NULL CHECK (code ~ '^[A-Z0-9][A-Z0-9_.-]{0,39}$'),
    name               text          NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    location_type      location_type NOT NULL,
    active             boolean       NOT NULL DEFAULT true,
    version            integer       NOT NULL DEFAULT 1 CHECK (version > 0),
    created_at         timestamptz   NOT NULL DEFAULT now(),
    updated_at         timestamptz   NOT NULL DEFAULT now(),
    UNIQUE (organization_id, code),
    UNIQUE (organization_id, id),
    -- A child location must be in the same branch as its parent.
    UNIQUE (organization_id, branch_id, id),
    CHECK (parent_location_id IS NULL OR parent_location_id <> id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, branch_id, parent_location_id)
        REFERENCES locations (organization_id, branch_id, id)
);

CREATE INDEX locations_branch_idx ON locations (organization_id, branch_id);

-- ---------------------------------------------------------------------------
-- Permission catalogue and system roles
-- ---------------------------------------------------------------------------

-- 'organization' permissions apply across the organization (e.g. user management).
-- 'branch' permissions also need a branch grant (or all-branches access) to be usable.
CREATE TYPE permission_scope AS ENUM ('organization', 'branch');

CREATE TABLE permissions (
    code        text             PRIMARY KEY CHECK (code ~ '^[a-z]+(\.[a-z_]+)+$'),
    scope       permission_scope NOT NULL,
    description text             NOT NULL
);

CREATE TABLE roles (
    code        text    PRIMARY KEY CHECK (code ~ '^[a-z][a-z_]{1,49}$'),
    name        text    NOT NULL,
    description text    NOT NULL,
    -- System roles are defined by migrations; organizations cannot edit them.
    is_system   boolean NOT NULL DEFAULT true
);

CREATE TABLE role_permissions (
    role_code       text NOT NULL REFERENCES roles (code),
    permission_code text NOT NULL REFERENCES permissions (code),
    PRIMARY KEY (role_code, permission_code)
);

-- ---------------------------------------------------------------------------
-- Users, memberships and grants
-- ---------------------------------------------------------------------------

-- invited: created by an administrator, not yet linked to an identity-provider account.
-- active:  linked and allowed to authenticate.
-- disabled: blocked everywhere, regardless of memberships.
CREATE TYPE user_status AS ENUM ('invited', 'active', 'disabled');

CREATE TABLE users (
    id                      uuid        PRIMARY KEY,
    email                   text        NOT NULL CHECK (email ~ '^[^@\s]+@[^@\s]+$' AND length(email) <= 320),
    display_name            text        NOT NULL CHECK (length(btrim(display_name)) BETWEEN 1 AND 200),
    -- Identity-provider account (Keycloak issuer + subject). The only authentication link
    -- after first sign-in; later email changes in the provider do not re-link accounts.
    idp_issuer              text,
    idp_subject             text,
    status                  user_status NOT NULL DEFAULT 'invited',
    -- Tokens issued at or before this instant are rejected (admin "revoke all sessions").
    sessions_revoked_before timestamptz,
    linked_at               timestamptz,
    version                 integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    created_at              timestamptz NOT NULL DEFAULT now(),
    updated_at              timestamptz NOT NULL DEFAULT now(),
    CHECK ((idp_issuer IS NULL) = (idp_subject IS NULL)),
    CHECK ((idp_subject IS NULL) = (linked_at IS NULL)),
    -- An active user must be linked; an invited user must not be.
    CHECK (status <> 'active' OR idp_subject IS NOT NULL),
    CHECK (status <> 'invited' OR idp_subject IS NULL),
    UNIQUE (idp_issuer, idp_subject)
);

CREATE UNIQUE INDEX users_email_unique ON users (lower(email));

CREATE TYPE membership_status AS ENUM ('active', 'suspended');

CREATE TABLE memberships (
    id                uuid              PRIMARY KEY,
    organization_id   uuid              NOT NULL REFERENCES organizations (id),
    user_id           uuid              NOT NULL REFERENCES users (id),
    status            membership_status NOT NULL DEFAULT 'active',
    -- Branch scope: every branch of the organization, or only rows in branch_grants.
    all_branches      boolean           NOT NULL DEFAULT false,
    -- User's selected working branch. Re-validated on every read; never trusted blindly.
    working_branch_id uuid,
    version           integer           NOT NULL DEFAULT 1 CHECK (version > 0),
    created_at        timestamptz       NOT NULL DEFAULT now(),
    updated_at        timestamptz       NOT NULL DEFAULT now(),
    UNIQUE (organization_id, user_id),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, working_branch_id) REFERENCES branches (organization_id, id)
);

CREATE INDEX memberships_user_idx ON memberships (user_id);

CREATE TABLE membership_roles (
    organization_id uuid NOT NULL,
    membership_id   uuid NOT NULL,
    role_code       text NOT NULL REFERENCES roles (code),
    PRIMARY KEY (membership_id, role_code),
    FOREIGN KEY (organization_id, membership_id) REFERENCES memberships (organization_id, id)
        ON DELETE CASCADE
);

CREATE TABLE branch_grants (
    organization_id uuid NOT NULL,
    membership_id   uuid NOT NULL,
    branch_id       uuid NOT NULL,
    PRIMARY KEY (membership_id, branch_id),
    FOREIGN KEY (organization_id, membership_id) REFERENCES memberships (organization_id, id)
        ON DELETE CASCADE,
    -- Composite key: a grant can never point at another organization's branch.
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id)
);

-- Identity-provider sessions signed out through the API. Access tokens carrying a listed
-- `sid` are rejected even before they expire. Rows may be pruned after `expires_at`.
CREATE TABLE revoked_sessions (
    idp_issuer  text        NOT NULL,
    session_id  text        NOT NULL CHECK (length(session_id) BETWEEN 1 AND 200),
    user_id     uuid        NOT NULL REFERENCES users (id),
    revoked_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    PRIMARY KEY (idp_issuer, session_id)
);

-- ---------------------------------------------------------------------------
-- Audit events (append-only)
-- ---------------------------------------------------------------------------

CREATE TYPE actor_type AS ENUM ('user', 'service', 'operator_cli');

CREATE TABLE audit_events (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    actor_type      actor_type  NOT NULL,
    actor_user_id   uuid        REFERENCES users (id),
    -- Free-text label for service/CLI actors, e.g. the OS user running the CLI.
    actor_label     text        CHECK (actor_label IS NULL OR length(actor_label) <= 200),
    session_id      text,
    action          text        NOT NULL CHECK (action ~ '^[a-z]+(\.[a-z_]+)+$'),
    object_type     text        NOT NULL CHECK (length(object_type) BETWEEN 1 AND 100),
    object_id       uuid,
    reason          text        CHECK (reason IS NULL OR length(reason) <= 2000),
    -- Safe before/after values only. Never tokens, passwords or connection strings.
    changes         jsonb       NOT NULL DEFAULT '{}'::jsonb,
    request_id      text        CHECK (request_id IS NULL OR length(request_id) <= 200),
    occurred_at     timestamptz NOT NULL DEFAULT now(),
    CHECK (actor_type <> 'user' OR actor_user_id IS NOT NULL)
);

CREATE INDEX audit_events_org_idx ON audit_events (organization_id, id DESC);
CREATE INDEX audit_events_object_idx ON audit_events (organization_id, object_type, object_id);

CREATE FUNCTION reject_audit_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'audit_events is append-only' USING ERRCODE = 'insufficient_privilege';
END;
$$;

CREATE TRIGGER audit_events_append_only
    BEFORE UPDATE OR DELETE ON audit_events
    FOR EACH ROW EXECUTE FUNCTION reject_audit_mutation();

CREATE TRIGGER audit_events_no_truncate
    BEFORE TRUNCATE ON audit_events
    FOR EACH STATEMENT EXECUTE FUNCTION reject_audit_mutation();

-- ---------------------------------------------------------------------------
-- Idempotency records
-- ---------------------------------------------------------------------------

-- Claimed inside the same transaction as the command. A concurrent duplicate blocks on the
-- primary key until the first commits, then replays the stored response. A failed command
-- rolls back its claim, so a retry runs again. Retention: kept indefinitely for now; a prune
-- job must never remove keys whose retry could recreate an irreversible effect.
CREATE TABLE idempotency_records (
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    scope           text        NOT NULL CHECK (length(scope) BETWEEN 1 AND 100),
    key             text        NOT NULL CHECK (length(key) BETWEEN 1 AND 200),
    request_hash    text        NOT NULL CHECK (length(request_hash) = 64),
    actor_user_id   uuid        REFERENCES users (id),
    response        jsonb,
    created_at      timestamptz NOT NULL DEFAULT now(),
    completed_at    timestamptz,
    PRIMARY KEY (organization_id, scope, key),
    CHECK ((response IS NULL) = (completed_at IS NULL))
);

-- ---------------------------------------------------------------------------
-- Seed: permission catalogue (must match medina_domain::identity::Permission)
-- ---------------------------------------------------------------------------

INSERT INTO permissions (code, scope, description) VALUES
    ('organization.branch.manage',      'organization', 'Create and edit branches and locations'),
    ('identity.user.read',              'organization', 'View users, their roles and branch access'),
    ('identity.user.manage',            'organization', 'Invite users, change roles and branch access, suspend'),
    ('identity.session.revoke',         'organization', 'Revoke another user''s sessions'),
    ('audit.read',                      'organization', 'Read audit events'),
    ('catalogue.read',                  'organization', 'View products, SKUs and packaging'),
    ('catalogue.draft',                 'organization', 'Create and edit draft catalogue items'),
    ('catalogue.approve',               'organization', 'Approve and activate catalogue items'),
    ('pricing.manage',                  'organization', 'Maintain price lists and rules'),
    ('procurement.supplier.manage',     'organization', 'Maintain suppliers and supplier items'),
    ('procurement.po.draft',            'organization', 'Draft and submit purchase orders'),
    ('procurement.po.approve',          'organization', 'Approve purchase orders'),
    ('planning.replenishment.run',      'organization', 'Run replenishment and purchasing plans'),
    ('planning.suggestion.approve',     'organization', 'Approve replenishment suggestions'),
    ('imports.approve',                 'organization', 'Approve a legacy import'),
    ('imports.commit',                  'organization', 'Commit an approved legacy import'),
    ('accounts.read',                   'organization', 'View customer account balances and statements'),
    ('customers.read',                  'branch',       'Look up customers'),
    ('customers.manage',                'branch',       'Create and edit customers, contacts and addresses'),
    ('pricing.quote',                   'branch',       'Request customer price quotes'),
    ('pricing.override',                'branch',       'Override a quoted price with a reason'),
    ('sales.order.create',              'branch',       'Create and edit draft sales orders'),
    ('sales.order.confirm',             'branch',       'Confirm sales orders'),
    ('sales.order.approve_exception',   'branch',       'Approve commercial exceptions on orders'),
    ('sales.callback.manage',           'branch',       'Manage telesales callbacks and call records'),
    ('inventory.stock.read',            'branch',       'View stock availability'),
    ('inventory.batch.read',            'branch',       'View batch and expiry detail'),
    ('inventory.reserve',               'branch',       'Reserve and release stock'),
    ('inventory.issue.post',            'branch',       'Post customer issues'),
    ('inventory.pick',                  'branch',       'Perform pick tasks'),
    ('inventory.dispatch.post',         'branch',       'Post dispatches'),
    ('inventory.receive.post',          'branch',       'Post goods receipts'),
    ('inventory.quality.release',       'branch',       'Release, block and disposition inspected stock'),
    ('inventory.count.post',            'branch',       'Record stock counts'),
    ('inventory.count.approve',         'branch',       'Approve stock count variances'),
    ('inventory.adjust.post',           'branch',       'Post reasoned stock adjustments'),
    ('inventory.writeoff.post',         'branch',       'Post write-offs'),
    ('transfers.request',               'branch',       'Request branch transfers'),
    ('transfers.approve',               'branch',       'Approve branch transfers'),
    ('transfers.dispatch',              'branch',       'Dispatch approved transfers'),
    ('transfers.receive',               'branch',       'Receive transfers and record discrepancies');

-- ---------------------------------------------------------------------------
-- Seed: system roles (PRD §4). Administrator manages access and structure only;
-- it has no stock-posting or pricing permissions and no bypass path.
-- ---------------------------------------------------------------------------

INSERT INTO roles (code, name, description) VALUES
    ('system_admin',        'System administrator', 'User access, branch setup, configuration. Cannot post stock or erase history.'),
    ('catalogue_steward',   'Catalogue steward',    'Draft, review and approve products, SKUs and packaging'),
    ('telesales_agent',     'Telesales agent',      'Customer lookup, quotes, orders and callbacks in assigned branches'),
    ('sales_supervisor',    'Sales supervisor',     'Commercial exceptions, order approvals and price overrides'),
    ('warehouse_operator',  'Warehouse operator',   'Pick, dispatch, count and receive'),
    ('branch_operator',     'Branch operator',      'Assigned branch stock, transfer requests and receipt'),
    ('procurement_officer', 'Procurement officer',  'Supplier records and draft purchase orders'),
    ('stock_planner',       'Stock planner',        'Replenishment and supply recommendations'),
    ('quality_officer',     'Quality officer',      'Release, block and disposition stock'),
    ('accounts_user',       'Accounts user',        'Payment allocation and statements (later increments)'),
    ('auditor',             'Auditor',              'Read-only evidence; no mutation privileges');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('system_admin', 'organization.branch.manage'),
    ('system_admin', 'identity.user.read'),
    ('system_admin', 'identity.user.manage'),
    ('system_admin', 'identity.session.revoke'),
    ('system_admin', 'audit.read'),

    ('catalogue_steward', 'catalogue.read'),
    ('catalogue_steward', 'catalogue.draft'),
    ('catalogue_steward', 'catalogue.approve'),
    ('catalogue_steward', 'imports.approve'),

    ('telesales_agent', 'catalogue.read'),
    ('telesales_agent', 'customers.read'),
    ('telesales_agent', 'pricing.quote'),
    ('telesales_agent', 'sales.order.create'),
    ('telesales_agent', 'sales.order.confirm'),
    ('telesales_agent', 'sales.callback.manage'),
    ('telesales_agent', 'inventory.stock.read'),
    ('telesales_agent', 'inventory.reserve'),

    ('sales_supervisor', 'catalogue.read'),
    ('sales_supervisor', 'customers.read'),
    ('sales_supervisor', 'customers.manage'),
    ('sales_supervisor', 'pricing.quote'),
    ('sales_supervisor', 'pricing.override'),
    ('sales_supervisor', 'sales.order.create'),
    ('sales_supervisor', 'sales.order.confirm'),
    ('sales_supervisor', 'sales.order.approve_exception'),
    ('sales_supervisor', 'sales.callback.manage'),
    ('sales_supervisor', 'inventory.stock.read'),
    ('sales_supervisor', 'inventory.batch.read'),
    ('sales_supervisor', 'inventory.reserve'),

    ('warehouse_operator', 'catalogue.read'),
    ('warehouse_operator', 'inventory.stock.read'),
    ('warehouse_operator', 'inventory.batch.read'),
    ('warehouse_operator', 'inventory.pick'),
    ('warehouse_operator', 'inventory.issue.post'),
    ('warehouse_operator', 'inventory.dispatch.post'),
    ('warehouse_operator', 'inventory.receive.post'),
    ('warehouse_operator', 'inventory.count.post'),
    ('warehouse_operator', 'transfers.dispatch'),
    ('warehouse_operator', 'transfers.receive'),

    ('branch_operator', 'catalogue.read'),
    ('branch_operator', 'inventory.stock.read'),
    ('branch_operator', 'inventory.batch.read'),
    ('branch_operator', 'inventory.count.post'),
    ('branch_operator', 'transfers.request'),
    ('branch_operator', 'transfers.receive'),

    ('procurement_officer', 'catalogue.read'),
    ('procurement_officer', 'inventory.stock.read'),
    ('procurement_officer', 'procurement.supplier.manage'),
    ('procurement_officer', 'procurement.po.draft'),

    ('stock_planner', 'catalogue.read'),
    ('stock_planner', 'inventory.stock.read'),
    ('stock_planner', 'planning.replenishment.run'),
    ('stock_planner', 'transfers.request'),

    ('quality_officer', 'catalogue.read'),
    ('quality_officer', 'inventory.stock.read'),
    ('quality_officer', 'inventory.batch.read'),
    ('quality_officer', 'inventory.quality.release'),

    ('accounts_user', 'customers.read'),
    ('accounts_user', 'accounts.read'),

    ('auditor', 'audit.read'),
    ('auditor', 'identity.user.read'),
    ('auditor', 'catalogue.read'),
    ('auditor', 'customers.read'),
    ('auditor', 'accounts.read'),
    ('auditor', 'inventory.stock.read'),
    ('auditor', 'inventory.batch.read');
