-- Sales module, slice 1, phase 1 (plan `sales-customers`; BD-47 to BD-50): customers, the
-- people to call there, where their orders go, and the branches' delivery routes.
--
-- A customer is numbered per organization (CUS-00001). Every member who reads customers at
-- any branch reads them all, because telesales at the main warehouse serve branch customers;
-- editing needs `customers.manage` at the customer's home branch. A walk-in account serves
-- every branch and has no home branch. Status says whether new orders can be confirmed:
-- on hold (drafts only) or blocked (no new orders), each with a reason.
--
-- Possible duplicates (same phone, same KRA PIN, same name once legal words are dropped) are
-- warned about by the application and never refused here: two real businesses can share a
-- name or a number.

-- Holding and releasing a customer (finance, head of branch, sales supervisor), and blocking
-- or unblocking one (director). The super administrator gets both through its trigger.
INSERT INTO permissions (code, scope, description) VALUES
    ('customers.hold', 'branch', 'Put a customer on hold or release them, with a reason'),
    ('customers.block', 'organization', 'Block or unblock a customer, with a reason');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    -- Customers arrive by phone and at the counter (user, 2026-12-07).
    ('telesales_agent',  'customers.manage'),
    ('sales_clerk',      'customers.manage'),
    ('finance_officer',  'customers.hold'),
    ('branch_manager',   'customers.hold'),
    ('sales_supervisor', 'customers.hold'),
    ('director',         'customers.block')
ON CONFLICT DO NOTHING;

-- A branch's delivery routes (M2 Nyali). Kept by the dev seed until settings manage them.
CREATE TABLE delivery_routes (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    branch_id       uuid        NOT NULL,
    code            text        NOT NULL CHECK (code ~ '^[A-Z0-9][A-Z0-9-]{0,9}$'),
    name            text        NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    active          boolean     NOT NULL DEFAULT true,
    created_at      timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT delivery_routes_code_unique UNIQUE (organization_id, code),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id)
);

CREATE TRIGGER delivery_routes_no_delete BEFORE DELETE ON delivery_routes
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TYPE customer_type AS ENUM ('pharmacy', 'clinic', 'hospital', 'walk_in');
CREATE TYPE customer_payment_terms AS ENUM ('cash', 'days7', 'days14', 'days30', 'days60');
CREATE TYPE customer_status AS ENUM ('active', 'on_hold', 'blocked');
CREATE TYPE contact_purpose AS ENUM ('orders', 'accounts', 'deliveries', 'owner');

CREATE TABLE customer_numbers (
    organization_id uuid    PRIMARY KEY REFERENCES organizations (id),
    last_number     integer NOT NULL CHECK (last_number > 0)
);

CREATE TABLE customers (
    id               uuid                   PRIMARY KEY,
    organization_id  uuid                   NOT NULL REFERENCES organizations (id),
    number           integer                NOT NULL CHECK (number > 0),
    code             text                   NOT NULL GENERATED ALWAYS AS (
        'CUS-' || CASE WHEN number < 100000 THEN lpad(number::text, 5, '0') ELSE number::text END
    ) STORED,
    name             text                   NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    -- Search form of the name, and the form duplicates are compared on (legal words dropped;
    -- written by the application, see `medina_domain::sales::customers::name_key`).
    search_name      text                   GENERATED ALWAYS AS (catalogue_search_text(name)) STORED,
    name_key         text                   NOT NULL,
    customer_type    customer_type          NOT NULL,
    kra_pin          text                   CHECK (kra_pin ~ '^[A-Z][0-9]{9}[A-Z]$'),
    ppb_licence      text                   CHECK (ppb_licence IS NULL OR length(btrim(ppb_licence)) BETWEEN 1 AND 50),
    home_branch_id   uuid,
    price_level      price_level            NOT NULL,
    payment_terms    customer_payment_terms NOT NULL,
    status           customer_status        NOT NULL DEFAULT 'active',
    status_reason    text                   CHECK (status_reason IS NULL OR length(btrim(status_reason)) BETWEEN 1 AND 500),
    notes            text                   CHECK (notes IS NULL OR length(btrim(notes)) BETWEEN 1 AND 2000),
    -- The code in the system Medina is leaving, for re-import matching.
    legacy_code      text                   CHECK (legacy_code IS NULL OR length(btrim(legacy_code)) BETWEEN 1 AND 50),
    -- Made up for development and demos; never changes.
    synthetic        boolean                NOT NULL,
    version          integer                NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by       uuid                   NOT NULL REFERENCES users (id),
    created_at       timestamptz            NOT NULL DEFAULT now(),
    updated_by       uuid                   NOT NULL REFERENCES users (id),
    updated_at       timestamptz            NOT NULL DEFAULT now(),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, home_branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT customers_home_branch CHECK (customer_type = 'walk_in' OR home_branch_id IS NOT NULL),
    CONSTRAINT customers_status_reason CHECK ((status = 'active') = (status_reason IS NULL))
);

CREATE UNIQUE INDEX customers_legacy_code_unique
    ON customers (organization_id, legacy_code) WHERE legacy_code IS NOT NULL;
CREATE INDEX customers_name_idx ON customers (organization_id, name, id);
CREATE INDEX customers_search_name_idx ON customers (organization_id, search_name text_pattern_ops);
CREATE INDEX customers_name_key_idx ON customers (organization_id, name_key);
CREATE INDEX customers_kra_pin_idx ON customers (organization_id, kra_pin) WHERE kra_pin IS NOT NULL;
CREATE INDEX customers_home_branch_idx ON customers (organization_id, home_branch_id);
CREATE INDEX customers_status_idx ON customers (organization_id, status);

CREATE FUNCTION guard_customer() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.organization_id, NEW.number, NEW.synthetic, NEW.created_by, NEW.created_at)
       IS DISTINCT FROM
       (OLD.organization_id, OLD.number, OLD.synthetic, OLD.created_by, OLD.created_at) THEN
        RAISE EXCEPTION 'a customer''s number, organization, creator and synthetic flag never change'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER customers_guard BEFORE UPDATE ON customers
    FOR EACH ROW EXECUTE FUNCTION guard_customer();
CREATE TRIGGER customers_no_delete BEFORE DELETE ON customers
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER customers_no_truncate BEFORE TRUNCATE ON customers
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();

-- People to call at a customer, in order. Replaced as a set when the customer is edited
-- (the audit event keeps every earlier set).
CREATE TABLE customer_contacts (
    id               uuid            PRIMARY KEY,
    organization_id  uuid            NOT NULL,
    customer_id      uuid            NOT NULL,
    position         smallint        NOT NULL CHECK (position BETWEEN 1 AND 20),
    name             text            NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    purpose          contact_purpose NOT NULL,
    phone            text            CHECK (phone IS NULL OR length(btrim(phone)) BETWEEN 1 AND 31),
    phone_normalized text            CHECK (phone_normalized ~ '^\+254[1-9][0-9]{8}$'),
    email            text            CHECK (email IS NULL
                                            OR (length(email) <= 254 AND email ~ '^[^@\s]+@[^@\s]+\.[^@\s]+$')),
    is_primary       boolean         NOT NULL DEFAULT false,
    UNIQUE (customer_id, position),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    CONSTRAINT customer_contacts_phone_pair CHECK ((phone IS NULL) = (phone_normalized IS NULL))
);

CREATE UNIQUE INDEX customer_contacts_one_primary
    ON customer_contacts (customer_id, purpose) WHERE is_primary;
CREATE INDEX customer_contacts_phone_idx
    ON customer_contacts (organization_id, phone_normalized) WHERE phone_normalized IS NOT NULL;
CREATE INDEX customer_contacts_customer_idx ON customer_contacts (customer_id);

-- Where a customer's orders go, in order; one is the default. Replaced as a set when the
-- customer is edited.
CREATE TABLE customer_addresses (
    id              uuid     PRIMARY KEY,
    organization_id uuid     NOT NULL,
    customer_id     uuid     NOT NULL,
    position        smallint NOT NULL CHECK (position BETWEEN 1 AND 20),
    label           text     NOT NULL CHECK (length(btrim(label)) BETWEEN 1 AND 100),
    address         text     NOT NULL CHECK (length(btrim(address)) BETWEEN 1 AND 300),
    town            text     CHECK (town IS NULL OR length(btrim(town)) BETWEEN 1 AND 100),
    route_id        uuid,
    delivery_days   text[]   NOT NULL DEFAULT '{}'
        CHECK (delivery_days <@ ARRAY['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun']::text[]),
    is_default      boolean  NOT NULL DEFAULT false,
    UNIQUE (customer_id, position),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, route_id) REFERENCES delivery_routes (organization_id, id)
);

CREATE UNIQUE INDEX customer_addresses_one_default
    ON customer_addresses (customer_id) WHERE is_default;
CREATE INDEX customer_addresses_customer_idx ON customer_addresses (customer_id);
CREATE INDEX customer_addresses_route_idx ON customer_addresses (organization_id, route_id);
