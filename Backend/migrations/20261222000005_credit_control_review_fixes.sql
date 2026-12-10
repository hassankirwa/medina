-- Finance phase 8 review fixes (plan `finance`, decision log: bounced cheques, promises).
--
-- * A payment's reversal says why: `bounced` (a cheque returned unpaid) or `entered_in_error`
--   (keyed to the wrong customer, the wrong amount…). Only a cheque bounces. The bounced-cheque
--   credit rule reads `bounced` alone, so correcting a mistake no longer holds the customer.
--   Reversals made before this column existed: cheques count as bounced (what the rule read
--   until now), anything else as entered in error.
-- * A promise is kept by money recorded after it was made, up to its date
--   (`payment_promise_paid` now takes the promise's `created_at`): a payment recorded that
--   morning does not keep a promise made in the afternoon.

CREATE TYPE payment_reversal_kind AS ENUM ('bounced', 'entered_in_error');

ALTER TABLE customer_payments ADD COLUMN reversal_kind payment_reversal_kind;

-- The guard refuses any change to a reversed payment; the backfill sets the new column once.
ALTER TABLE customer_payments DISABLE TRIGGER customer_payments_fixed;
UPDATE customer_payments
SET reversal_kind = CASE WHEN method = 'cheque' THEN 'bounced'
                         ELSE 'entered_in_error' END::payment_reversal_kind
WHERE reversed_at IS NOT NULL;
ALTER TABLE customer_payments ENABLE TRIGGER customer_payments_fixed;

ALTER TABLE customer_payments
    ADD CONSTRAINT customer_payments_reversal_kind CHECK (
        (reversed_at IS NULL) = (reversal_kind IS NULL)
        AND (reversal_kind IS DISTINCT FROM 'bounced' OR method = 'cheque'));

DROP INDEX customer_payments_bounced_idx;
-- Bounced cheques of a customer, newest first (the bounced-cheque rule).
CREATE INDEX customer_payments_bounced_idx
    ON customer_payments (organization_id, customer_id, reversed_at DESC)
    WHERE reversal_kind = 'bounced';

DROP FUNCTION payment_promise_paid(uuid, uuid, date, date);

-- What the customer paid towards a promise made at `made_at`, by `to_day`: payments not
-- reversed, recorded after the promise and dated no later than `to_day`.
CREATE FUNCTION payment_promise_paid(org uuid, customer uuid, made_at timestamptz, to_day date)
RETURNS numeric LANGUAGE sql STABLE AS $$
    SELECT coalesce(sum(p.amount), 0)
    FROM customer_payments p
    WHERE p.organization_id = org AND p.customer_id = customer AND p.reversed_at IS NULL
      AND p.recorded_at >= made_at AND p.payment_date <= to_day;
$$;
