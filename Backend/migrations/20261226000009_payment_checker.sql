-- Finance revision F2 (plans/pending/finance-revision.md 4.1, 4.5, 5A): the payment checker and
-- confirmed money.
--
-- * `payment_checker_devices`: one company phone per branch. Finance proposes the pairing, the
--   director approves it (plan 9) and gets a one-time pairing code to type on the phone; the
--   phone trades it for its own token. Only hashes are kept. Either side may cancel at once.
-- * `payment_checker_senders` and `payment_message_patterns`: which senders count and how their
--   messages are read, kept on the server so a change of wording needs no new app (5A.3.7). No
--   receiving pattern is seeded: they must be written from real messages (5A.5). Only `MPESA`
--   is an approved sender to start.
-- * `payment_receipts`: the one "payment received" record that the phone, later Daraja, the
--   bank and statements all feed (5A.6). A receipt waits until a seller matches the customer's
--   code to it; then it carries the customer payment it became. One receipt per M-Pesa code.
-- * `payment_unread_messages`: what a phone could not read, for finance; balances removed.
-- * `payment_code_attempts`: every code a seller tried, for the five-wrong-codes stop (5A.4.4).
-- * `customer_payment_checks`: the hand check for when the phone is down (4.5): someone other
--   than the person who recorded the payment saw the money in Medina's own account.
-- * Permissions (plan 9): `finance.payment_checker.manage` (finance: propose and cancel phones,
--   patterns, the unread list), `finance.payment_checker.approve` (director: approve a phone),
--   `customers.payment.confirm` (match a customer's code to a payment, per branch) and
--   `customers.payment.check` (mark a payment checked by hand, never one's own, per branch).

INSERT INTO permissions (code, scope, description) VALUES
    ('finance.payment_checker.manage', 'organization',
     'Propose and cancel payment checker phones, keep their message patterns and senders, and clear messages they could not read'),
    ('finance.payment_checker.approve', 'organization',
     'Approve a payment checker phone for a branch'),
    ('customers.payment.confirm', 'branch',
     'Match the code a customer gives to a payment Medina received, and record it for the customer'),
    ('customers.payment.check', 'branch',
     'Mark a payment checked by hand after seeing it in Medina''s own account (never one''s own)');

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('finance_officer', 'finance.payment_checker.manage'),
    ('director', 'finance.payment_checker.approve'),
    ('sales_clerk', 'customers.payment.confirm'),
    ('telesales_agent', 'customers.payment.confirm'),
    ('branch_manager', 'customers.payment.confirm'),
    ('finance_officer', 'customers.payment.confirm'),
    ('sales_clerk', 'customers.payment.check'),
    ('telesales_agent', 'customers.payment.check'),
    ('branch_manager', 'customers.payment.check'),
    ('finance_officer', 'customers.payment.check');

CREATE TABLE payment_checker_devices (
    id                   uuid        PRIMARY KEY,
    organization_id      uuid        NOT NULL REFERENCES organizations (id),
    branch_id            uuid        NOT NULL,
    label                text        NOT NULL CHECK (length(btrim(label)) BETWEEN 1 AND 100),
    status               text        NOT NULL CHECK (status IN ('proposed', 'approved', 'paired', 'cancelled')),
    -- The branch's opening hours, for the silent-phone warning (site local time).
    opens_at             time        NOT NULL DEFAULT '07:00',
    closes_at            time        NOT NULL DEFAULT '20:00',
    proposed_by          uuid        NOT NULL REFERENCES users (id),
    proposed_at          timestamptz NOT NULL DEFAULT now(),
    approved_by          uuid        REFERENCES users (id),
    approved_at          timestamptz,
    -- SHA-256 of the one-time pairing code, until the phone uses it or it expires.
    pairing_code_hash    text        CHECK (pairing_code_hash IS NULL OR pairing_code_hash ~ '^[0-9a-f]{64}$'),
    pairing_expires_at   timestamptz,
    -- SHA-256 of the phone's own token.
    token_hash           text        UNIQUE CHECK (token_hash IS NULL OR token_hash ~ '^[0-9a-f]{64}$'),
    paired_at            timestamptz,
    app_version          text        CHECK (app_version IS NULL OR length(app_version) BETWEEN 1 AND 50),
    last_seen_at         timestamptz,
    cancelled_by         uuid        REFERENCES users (id),
    cancelled_at         timestamptz,
    cancel_reason        text        CHECK (cancel_reason IS NULL OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    version              integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT payment_checker_devices_hours CHECK (opens_at < closes_at),
    -- Four eyes (plan 9): finance proposes, someone else approves.
    CONSTRAINT payment_checker_devices_four_eyes CHECK (approved_by IS NULL OR approved_by <> proposed_by),
    CONSTRAINT payment_checker_devices_steps CHECK (
        (status = 'proposed' AND approved_at IS NULL AND token_hash IS NULL)
        OR (status = 'approved' AND approved_at IS NOT NULL AND token_hash IS NULL)
        OR (status = 'paired' AND approved_at IS NOT NULL AND token_hash IS NOT NULL
            AND paired_at IS NOT NULL AND pairing_code_hash IS NULL)
        OR (status = 'cancelled' AND cancelled_at IS NOT NULL)),
    CONSTRAINT payment_checker_devices_cancelled CHECK (
        (cancelled_at IS NULL) = (cancelled_by IS NULL)
        AND (cancelled_at IS NULL) = (cancel_reason IS NULL))
);

CREATE INDEX payment_checker_devices_branch_idx ON payment_checker_devices (organization_id, branch_id);

CREATE TABLE payment_checker_senders (
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    -- As the phone shows it: `MPESA`, the bank's sender name.
    sender          text        NOT NULL CHECK (sender ~ '^[A-Za-z0-9 ._+-]{2,30}$'),
    active          boolean     NOT NULL DEFAULT true,
    added_by        uuid        REFERENCES users (id),
    added_at        timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, sender)
);

INSERT INTO payment_checker_senders (organization_id, sender)
SELECT id, 'MPESA' FROM organizations;

CREATE FUNCTION seed_payment_checker_senders() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO payment_checker_senders (organization_id, sender) VALUES (NEW.id, 'MPESA')
    ON CONFLICT DO NOTHING;
    RETURN NEW;
END $$;

CREATE TRIGGER organizations_seed_payment_checker AFTER INSERT ON organizations
    FOR EACH ROW EXECUTE FUNCTION seed_payment_checker_senders();

CREATE TABLE payment_message_patterns (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    name            text        NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    sender          text        NOT NULL,
    -- Which of the branch's accounts a matching message is about.
    account_kind    text        NOT NULL CHECK (account_kind IN ('mpesa_till', 'gulf_bank')),
    -- A regular expression with named groups: amount (required), code, account, date, time,
    -- payer. Checked by the application when saved.
    pattern         text        NOT NULL CHECK (length(pattern) BETWEEN 1 AND 2000),
    date_order      text        NOT NULL DEFAULT 'dmy' CHECK (date_order IN ('dmy', 'mdy', 'ymd')),
    active          boolean     NOT NULL DEFAULT true,
    version         integer     NOT NULL DEFAULT 1 CHECK (version > 0),
    updated_by      uuid        NOT NULL REFERENCES users (id),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, sender) REFERENCES payment_checker_senders (organization_id, sender)
);

CREATE TABLE payment_receipts (
    id                uuid        PRIMARY KEY,
    organization_id   uuid        NOT NULL REFERENCES organizations (id),
    -- The branch whose account received the money (5.4: the money is that branch's).
    branch_id         uuid        NOT NULL,
    account_kind      text        NOT NULL CHECK (account_kind IN ('mpesa_till', 'gulf_bank')),
    account_ref       text        CHECK (account_ref IS NULL OR length(account_ref) BETWEEN 1 AND 50),
    source            text        NOT NULL CHECK (source IN ('phone', 'daraja', 'bank', 'statement')),
    device_id         uuid,
    -- The phone's own id for the message: the same message sent twice makes one record.
    client_message_id text        CHECK (client_message_id IS NULL OR length(client_message_id) BETWEEN 1 AND 100),
    code              text        CHECK (code IS NULL OR code ~ '^[A-Z0-9]{10}$'),
    amount            numeric     NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1000000000000),
    received_at       timestamptz NOT NULL,
    payer_name        text        CHECK (payer_name IS NULL OR length(payer_name) BETWEEN 1 AND 200),
    pattern_id        uuid        REFERENCES payment_message_patterns (id),
    status            text        NOT NULL DEFAULT 'waiting' CHECK (status IN ('waiting', 'confirmed')),
    customer_id       uuid,
    payment_id        uuid,
    confirmed_by      uuid        REFERENCES users (id),
    confirmed_at      timestamptz,
    created_at        timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, device_id) REFERENCES payment_checker_devices (organization_id, id),
    FOREIGN KEY (organization_id, payment_id) REFERENCES customer_payments (organization_id, id),
    CONSTRAINT payment_receipts_confirmed CHECK (
        (status = 'confirmed') = (payment_id IS NOT NULL)
        AND (payment_id IS NULL) = (customer_id IS NULL)
        AND (payment_id IS NULL) = (confirmed_by IS NULL)
        AND (payment_id IS NULL) = (confirmed_at IS NULL)),
    CONSTRAINT payment_receipts_phone CHECK (
        source <> 'phone' OR (device_id IS NOT NULL AND client_message_id IS NOT NULL))
);

-- One record per M-Pesa code, whichever source saw it first.
CREATE UNIQUE INDEX payment_receipts_code ON payment_receipts (organization_id, code) WHERE code IS NOT NULL;
CREATE UNIQUE INDEX payment_receipts_message ON payment_receipts (organization_id, device_id, client_message_id)
    WHERE device_id IS NOT NULL;
CREATE UNIQUE INDEX payment_receipts_payment ON payment_receipts (organization_id, payment_id)
    WHERE payment_id IS NOT NULL;
CREATE INDEX payment_receipts_waiting_idx ON payment_receipts (organization_id, branch_id, received_at DESC)
    WHERE status = 'waiting';

-- A receipt is evidence: it only ever moves from waiting to confirmed, once.
CREATE FUNCTION guard_payment_receipts() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'payment receipts are never deleted'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'payment_receipts_fixed';
    END IF;
    IF OLD.status <> 'waiting' OR NEW.status <> 'confirmed'
       OR (NEW.id, NEW.organization_id, NEW.branch_id, NEW.account_kind, NEW.account_ref, NEW.source,
           NEW.device_id, NEW.client_message_id, NEW.code, NEW.amount, NEW.received_at,
           NEW.payer_name, NEW.pattern_id, NEW.created_at)
          IS DISTINCT FROM
          (OLD.id, OLD.organization_id, OLD.branch_id, OLD.account_kind, OLD.account_ref, OLD.source,
           OLD.device_id, OLD.client_message_id, OLD.code, OLD.amount, OLD.received_at,
           OLD.payer_name, OLD.pattern_id, OLD.created_at) THEN
        RAISE EXCEPTION 'a payment receipt only moves from waiting to confirmed'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'payment_receipts_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER payment_receipts_fixed BEFORE UPDATE OR DELETE ON payment_receipts
    FOR EACH ROW EXECUTE FUNCTION guard_payment_receipts();

CREATE TABLE payment_unread_messages (
    id                uuid        PRIMARY KEY,
    organization_id   uuid        NOT NULL REFERENCES organizations (id),
    branch_id         uuid        NOT NULL,
    device_id         uuid        NOT NULL,
    client_message_id text        NOT NULL CHECK (length(client_message_id) BETWEEN 1 AND 100),
    sender            text        NOT NULL,
    -- With any balance removed.
    text              text        NOT NULL CHECK (length(text) BETWEEN 1 AND 1000),
    received_at       timestamptz NOT NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    resolved_by       uuid        REFERENCES users (id),
    resolved_at       timestamptz,
    resolve_note      text        CHECK (resolve_note IS NULL OR length(btrim(resolve_note)) BETWEEN 1 AND 500),
    UNIQUE (organization_id, device_id, client_message_id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, device_id) REFERENCES payment_checker_devices (organization_id, id),
    CONSTRAINT payment_unread_messages_resolved CHECK (
        (resolved_at IS NULL) = (resolved_by IS NULL) AND (resolved_at IS NULL) = (resolve_note IS NULL))
);

CREATE TABLE payment_code_attempts (
    id              uuid        PRIMARY KEY,
    -- The order attempts were made in: a stop is cleared for what came before, whatever the
    -- clocks say.
    seq             bigint      GENERATED ALWAYS AS IDENTITY UNIQUE,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    branch_id       uuid        NOT NULL,
    user_id         uuid        NOT NULL REFERENCES users (id),
    -- What was typed, cut to 20 characters (a pasted message is never kept).
    code_tried      text        CHECK (code_tried IS NULL OR length(code_tried) BETWEEN 1 AND 20),
    outcome         text        NOT NULL CHECK (outcome IN ('confirmed', 'not_seen', 'used', 'unreadable', 'cleared')),
    -- Who cleared a stop (the head of branch), for `cleared`.
    cleared_user_id uuid        REFERENCES users (id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    CONSTRAINT payment_code_attempts_cleared CHECK ((outcome = 'cleared') = (cleared_user_id IS NOT NULL))
);

CREATE INDEX payment_code_attempts_user_idx ON payment_code_attempts (organization_id, user_id, created_at DESC);

CREATE TRIGGER payment_code_attempts_no_change BEFORE UPDATE OR DELETE ON payment_code_attempts
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TABLE customer_payment_checks (
    organization_id uuid        NOT NULL,
    payment_id      uuid        NOT NULL,
    checked_by      uuid        NOT NULL REFERENCES users (id),
    checked_at      timestamptz NOT NULL DEFAULT now(),
    note            text        NOT NULL CHECK (length(btrim(note)) BETWEEN 1 AND 500),
    PRIMARY KEY (organization_id, payment_id),
    FOREIGN KEY (organization_id, payment_id) REFERENCES customer_payments (organization_id, id)
);

-- 4.5: the checker is never the person who recorded the payment.
CREATE FUNCTION guard_customer_payment_checks() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM customer_payments
               WHERE id = NEW.payment_id AND recorded_by = NEW.checked_by) THEN
        RAISE EXCEPTION 'a payment is checked by someone other than who recorded it'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'customer_payment_checks_not_own';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER customer_payment_checks_not_own BEFORE INSERT ON customer_payment_checks
    FOR EACH ROW EXECUTE FUNCTION guard_customer_payment_checks();
CREATE TRIGGER customer_payment_checks_no_change BEFORE UPDATE OR DELETE ON customer_payment_checks
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
