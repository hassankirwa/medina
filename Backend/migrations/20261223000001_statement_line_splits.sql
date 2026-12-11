-- Finance gaps G3: one statement line of money in split across several customers.
--
-- Each part is a customer payment recorded from the line, for an amount; the parts' live
-- amounts never exceed the line. The line is matched when its parts add up to it; its
-- payment_id and customer_id name the first part (the matched check needs one).
--
-- A payment reversed as entered in error puts its line back to unmatched (any match, split or
-- not): its part is undone (kept as history) and the line's open amount is what the live
-- parts leave. A bounced cheque's reversal leaves the line alone: the bank did pay it in.

CREATE TABLE statement_line_payments (
    organization_id uuid        NOT NULL,
    line_id         uuid        NOT NULL,
    payment_id      uuid        NOT NULL,
    customer_id     uuid        NOT NULL,
    amount          numeric     NOT NULL CHECK (amount > 0 AND scale(amount) <= 2),
    created_by      uuid        NOT NULL REFERENCES users (id),
    created_at      timestamptz NOT NULL DEFAULT now(),
    undone_at       timestamptz,
    undone_by       uuid        REFERENCES users (id),
    PRIMARY KEY (organization_id, payment_id),
    FOREIGN KEY (organization_id, line_id) REFERENCES statement_lines (organization_id, id),
    FOREIGN KEY (organization_id, payment_id) REFERENCES customer_payments (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    CONSTRAINT statement_line_payments_undone CHECK ((undone_at IS NULL) = (undone_by IS NULL))
);

CREATE INDEX statement_line_payments_line_idx
    ON statement_line_payments (organization_id, line_id) WHERE undone_at IS NULL;

CREATE TRIGGER statement_line_payments_no_delete BEFORE DELETE ON statement_line_payments
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- Only undoing may change a part, once.
CREATE FUNCTION statement_line_payments_guard() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.undone_at IS NOT NULL
       OR NEW.organization_id <> OLD.organization_id OR NEW.line_id <> OLD.line_id
       OR NEW.payment_id <> OLD.payment_id OR NEW.customer_id <> OLD.customer_id
       OR NEW.amount <> OLD.amount OR NEW.created_by <> OLD.created_by
       OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'a statement line part is only ever undone, once'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER statement_line_payments_guard BEFORE UPDATE ON statement_line_payments
    FOR EACH ROW EXECUTE FUNCTION statement_line_payments_guard();

-- The live parts never add up to more than the line.
CREATE FUNCTION statement_line_payments_within() RETURNS trigger
    LANGUAGE plpgsql AS $$
DECLARE
    line_amount numeric;
    live        numeric;
BEGIN
    SELECT amount INTO line_amount FROM statement_lines
     WHERE organization_id = NEW.organization_id AND id = NEW.line_id;
    SELECT coalesce(sum(amount), 0) INTO live FROM statement_line_payments
     WHERE organization_id = NEW.organization_id AND line_id = NEW.line_id AND undone_at IS NULL;
    IF live > line_amount THEN
        RAISE EXCEPTION 'the parts add up to more than the statement line'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END $$;

CREATE CONSTRAINT TRIGGER statement_line_payments_within
    AFTER INSERT ON statement_line_payments
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION statement_line_payments_within();
