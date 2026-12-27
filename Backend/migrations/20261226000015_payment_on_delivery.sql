-- Finance F4, plan `finance-revision` section 6: payment on delivery. Goods may travel
-- unpaid; they are not handed over unpaid.
--
-- * A customer on cash terms pays before the counter hands goods over and before a stop is
--   marked delivered, unless the head of branch released the order with a reason (early
--   hand-over, or delivery on credit decided before the driver leaves). Releases are kept and
--   listed as the day's exceptions.
-- * The driver's collection at each stop (method, amount, M-Pesa code) is kept beside what
--   was due, for the run's expected / collected / difference.
-- * A driver's run page is opened by a private link (BD-64, changing BD-49): one run only,
--   read-only, nothing once the run closes or the link is cancelled. Only the token's SHA-256
--   is kept.
-- * Payments waiting for a match alert again after `payments.alert_repeat_minutes` and reach
--   the head of branch after `payments.escalate_minutes` (accountant may change both).

CREATE TABLE order_payment_releases (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    order_id        uuid        NOT NULL,
    -- hand_over_early: the counter may hand over before payment;
    -- deliver_on_credit: the stop may be marked delivered without payment.
    kind            text        NOT NULL CHECK (kind IN ('hand_over_early', 'deliver_on_credit')),
    reason          text        NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    released_by     uuid        NOT NULL REFERENCES users (id),
    released_at     timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id)
);

CREATE UNIQUE INDEX order_payment_releases_once ON order_payment_releases (order_id, kind);
CREATE INDEX order_payment_releases_day ON order_payment_releases (organization_id, released_at);

CREATE FUNCTION guard_order_payment_release() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'a payment release is kept as given' USING ERRCODE = 'check_violation';
END $$;

CREATE TRIGGER order_payment_releases_guard BEFORE UPDATE OR DELETE ON order_payment_releases
    FOR EACH ROW EXECUTE FUNCTION guard_order_payment_release();

CREATE TABLE delivery_stop_collections (
    stop_id         uuid          PRIMARY KEY REFERENCES delivery_run_stops (id),
    organization_id uuid          NOT NULL,
    run_id          uuid          NOT NULL,
    order_id        uuid          NOT NULL,
    method          text          NOT NULL CHECK (method IN ('cash', 'mpesa')),
    amount          numeric(14,2) NOT NULL CHECK (amount >= 0 AND scale(amount) <= 2),
    -- What the order still had to pay when the stop was recorded.
    expected        numeric(14,2) NOT NULL CHECK (expected >= 0),
    code            text          CHECK (code IS NULL OR code ~ '^[A-Z0-9]{6,20}$'),
    recorded_by     uuid          NOT NULL REFERENCES users (id),
    recorded_at     timestamptz   NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, run_id) REFERENCES delivery_runs (organization_id, id),
    FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders (organization_id, id),
    CONSTRAINT delivery_stop_collections_code CHECK ((method = 'mpesa') = (code IS NOT NULL))
);

CREATE INDEX delivery_stop_collections_run ON delivery_stop_collections (run_id);

CREATE TABLE delivery_run_links (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    run_id          uuid        NOT NULL,
    token_hash      text        NOT NULL UNIQUE CHECK (token_hash ~ '^[0-9a-f]{64}$'),
    created_by      uuid        NOT NULL REFERENCES users (id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    cancelled_by    uuid        REFERENCES users (id),
    cancelled_at    timestamptz,
    FOREIGN KEY (organization_id, run_id) REFERENCES delivery_runs (organization_id, id),
    CONSTRAINT delivery_run_links_cancelled CHECK ((cancelled_at IS NULL) = (cancelled_by IS NULL))
);

-- One live link a run: a new one is made after cancelling the old.
CREATE UNIQUE INDEX delivery_run_links_live ON delivery_run_links (run_id) WHERE cancelled_at IS NULL;

ALTER TABLE organization_compliance
    ADD COLUMN payments_alert_repeat_minutes smallint NOT NULL DEFAULT 2
        CHECK (payments_alert_repeat_minutes BETWEEN 1 AND 60),
    ADD COLUMN payments_escalate_minutes smallint NOT NULL DEFAULT 5
        CHECK (payments_escalate_minutes BETWEEN 1 AND 240);
