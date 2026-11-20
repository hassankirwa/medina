-- Increment 2a review: a duplicate flag is answered once (ADR 0009 §5).
--
-- The application refuses a second answer; this guard keeps any other writer (2d import, a
-- manual fix) from flipping `duplicate` to `not_duplicate`, which would unblock a confirmed
-- copy. Stale flags may still be deleted when a draft's identity changes.

CREATE FUNCTION catalogue_duplicate_flag_answered_once() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.resolution <> 'open' THEN
        RAISE EXCEPTION 'duplicate flag % was already answered %', OLD.id, OLD.resolution
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER catalogue_duplicate_flags_answered_once
    BEFORE UPDATE ON catalogue_duplicate_flags
    FOR EACH ROW EXECUTE FUNCTION catalogue_duplicate_flag_answered_once();
