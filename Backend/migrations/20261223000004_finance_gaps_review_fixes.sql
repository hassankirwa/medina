-- Finance gaps review fixes.
--
-- One payment stands for one statement line. `statement_lines_payment_once` covers lines that
-- name a payment; a split line's later parts are named only in `statement_line_payments`, so
-- these triggers keep the two together: a line is never matched to a payment that is a live
-- part of another line, and a part is never a payment another matched line names.

CREATE FUNCTION statement_lines_payment_not_a_part() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status = 'matched' AND NEW.payment_id IS NOT NULL
       AND EXISTS (SELECT 1 FROM statement_line_payments sp
                   WHERE sp.organization_id = NEW.organization_id
                     AND sp.payment_id = NEW.payment_id
                     AND sp.line_id <> NEW.id AND sp.undone_at IS NULL) THEN
        RAISE EXCEPTION 'that payment already stands for another statement line'
            USING ERRCODE = 'unique_violation', CONSTRAINT = 'statement_lines_payment_once';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER statement_lines_payment_not_a_part
    BEFORE INSERT OR UPDATE OF status, payment_id ON statement_lines
    FOR EACH ROW EXECUTE FUNCTION statement_lines_payment_not_a_part();

CREATE FUNCTION statement_line_payments_not_matched_elsewhere() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM statement_lines l
               WHERE l.organization_id = NEW.organization_id AND l.payment_id = NEW.payment_id
                 AND l.id <> NEW.line_id AND l.status = 'matched') THEN
        RAISE EXCEPTION 'that payment already stands for another statement line'
            USING ERRCODE = 'unique_violation', CONSTRAINT = 'statement_lines_payment_once';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER statement_line_payments_not_matched_elsewhere
    BEFORE INSERT ON statement_line_payments
    FOR EACH ROW EXECUTE FUNCTION statement_line_payments_not_matched_elsewhere();
