-- Sales slice 2, phase 4 (plan `sales-orders`, rule 10): telesales call records and callbacks.
--
-- Calls are entered by hand (PRD FR-06: no telephony). An agent starts a record when the phone
-- rings or before dialling, may take an order in it, and ends it with an outcome; a record for a
-- call already made is started and ended at once. A callback is a promise to ring a customer at
-- a set time: open → in progress → completed, or cancelled; completing one may schedule the
-- next. Both belong to a site, where `sales.callback.manage` is checked; no new permission.

CREATE TYPE sales_call_direction AS ENUM ('inbound', 'outbound');
CREATE TYPE sales_call_status AS ENUM ('in_progress', 'ended');
CREATE TYPE sales_call_outcome AS ENUM (
    'order_taken', 'callback_scheduled', 'information', 'no_answer', 'not_interested',
    'complaint', 'other');
CREATE TYPE sales_callback_status AS ENUM ('open', 'in_progress', 'completed', 'cancelled');

CREATE TABLE sales_call_numbers (
    organization_id uuid    PRIMARY KEY REFERENCES organizations (id),
    last_number     integer NOT NULL CHECK (last_number > 0)
);

CREATE TABLE sales_callbacks (
    id               uuid                  PRIMARY KEY,
    organization_id  uuid                  NOT NULL REFERENCES organizations (id),
    site_id          uuid                  NOT NULL,
    customer_id      uuid                  NOT NULL,
    assignee_id      uuid                  NOT NULL REFERENCES users (id),
    due_at           timestamptz           NOT NULL,
    reason           text                  NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    status           sales_callback_status NOT NULL DEFAULT 'open',
    outcome          text                  CHECK (outcome IS NULL OR length(btrim(outcome)) BETWEEN 1 AND 1000),
    -- The call it was promised in, the call that completed it, the one scheduled after it.
    source_call_id   uuid,
    completed_call_id uuid,
    next_callback_id uuid,
    created_by       uuid                  NOT NULL REFERENCES users (id),
    created_at       timestamptz           NOT NULL DEFAULT now(),
    updated_by       uuid                  NOT NULL REFERENCES users (id),
    updated_at       timestamptz           NOT NULL DEFAULT now(),
    closed_by        uuid                  REFERENCES users (id),
    closed_at        timestamptz,
    version          integer               NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, site_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, next_callback_id) REFERENCES sales_callbacks (organization_id, id),
    CONSTRAINT sales_callbacks_closed CHECK (
        (status IN ('completed', 'cancelled')) = (closed_at IS NOT NULL AND closed_by IS NOT NULL)),
    CONSTRAINT sales_callbacks_outcome CHECK (
        status NOT IN ('completed', 'cancelled') OR outcome IS NOT NULL)
);

CREATE INDEX sales_callbacks_assignee_due_idx ON sales_callbacks (organization_id, assignee_id, due_at)
    WHERE status IN ('open', 'in_progress');
CREATE INDEX sales_callbacks_customer_idx ON sales_callbacks (organization_id, customer_id, due_at DESC);
CREATE INDEX sales_callbacks_site_due_idx ON sales_callbacks (organization_id, site_id, due_at);

CREATE TABLE sales_calls (
    id               uuid                 PRIMARY KEY,
    organization_id  uuid                 NOT NULL REFERENCES organizations (id),
    number           integer              NOT NULL CHECK (number > 0),
    site_id          uuid                 NOT NULL,
    customer_id      uuid                 NOT NULL,
    direction        sales_call_direction NOT NULL,
    -- The number rung or ringing, as typed.
    phone            text                 CHECK (phone IS NULL OR length(btrim(phone)) BETWEEN 1 AND 40),
    agent_id         uuid                 NOT NULL REFERENCES users (id),
    started_at       timestamptz          NOT NULL,
    ended_at         timestamptz,
    duration_seconds integer              CHECK (duration_seconds IS NULL OR duration_seconds BETWEEN 0 AND 14400),
    status           sales_call_status    NOT NULL DEFAULT 'in_progress',
    outcome          sales_call_outcome,
    notes            text                 CHECK (notes IS NULL OR length(btrim(notes)) BETWEEN 1 AND 2000),
    order_id         uuid,
    -- The callback this call works on, if any.
    callback_id      uuid,
    created_at       timestamptz          NOT NULL DEFAULT now(),
    version          integer              NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, site_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    FOREIGN KEY (organization_id, callback_id) REFERENCES sales_callbacks (organization_id, id),
    CONSTRAINT sales_calls_ended CHECK (
        (status = 'ended') = (ended_at IS NOT NULL AND outcome IS NOT NULL
                              AND duration_seconds IS NOT NULL)),
    CONSTRAINT sales_calls_order_outcome CHECK (outcome IS DISTINCT FROM 'order_taken' OR order_id IS NOT NULL)
);

-- An agent is on one call at a time.
CREATE UNIQUE INDEX sales_calls_one_open ON sales_calls (organization_id, agent_id)
    WHERE status = 'in_progress';
CREATE INDEX sales_calls_customer_idx ON sales_calls (organization_id, customer_id, number DESC);
CREATE INDEX sales_calls_agent_idx ON sales_calls (organization_id, agent_id, number DESC);
CREATE INDEX sales_calls_site_idx ON sales_calls (organization_id, site_id, number DESC);

ALTER TABLE sales_callbacks
    ADD FOREIGN KEY (organization_id, source_call_id) REFERENCES sales_calls (organization_id, id),
    ADD FOREIGN KEY (organization_id, completed_call_id) REFERENCES sales_calls (organization_id, id);
