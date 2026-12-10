-- Finance matching (plan `finance`, step 1.3): a payment, credit note or write-off settles an
-- invoice or bill by matching a debit line against a credit line of the same account and
-- customer or supplier. A match lowers both lines' balance due; undoing it ("Unmatch") puts
-- the amounts back and keeps the match as history. Nothing else changes a balance due.

CREATE TABLE finance_matches (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    debit_line_id   uuid        NOT NULL,
    credit_line_id  uuid        NOT NULL,
    amount          numeric     NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    matched_by      uuid        NOT NULL REFERENCES users (id),
    matched_at      timestamptz NOT NULL DEFAULT now(),
    undone_by       uuid        REFERENCES users (id),
    undone_at       timestamptz,
    undo_reason     text CHECK (undo_reason IS NULL OR length(btrim(undo_reason)) BETWEEN 1 AND 500),
    session_id      text,
    request_id      text,
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, debit_line_id) REFERENCES finance_open_items (organization_id, line_id),
    FOREIGN KEY (organization_id, credit_line_id) REFERENCES finance_open_items (organization_id, line_id),
    CONSTRAINT finance_matches_undone_together
        CHECK ((undone_by IS NULL) = (undone_at IS NULL) AND (undone_at IS NOT NULL OR undo_reason IS NULL))
);

CREATE INDEX finance_matches_debit_idx ON finance_matches (debit_line_id) WHERE undone_at IS NULL;
CREATE INDEX finance_matches_credit_idx ON finance_matches (credit_line_id) WHERE undone_at IS NULL;

-- A new match: the two lines fit together, and both balances drop. The open items' own check
-- (balance due between 0 and the amount) refuses matching more than is left.
CREATE FUNCTION apply_finance_match() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    d finance_open_items;
    c finance_open_items;
BEGIN
    -- Lock both items in a fixed order so two matches on the same lines cannot deadlock.
    PERFORM 1 FROM finance_open_items
    WHERE line_id IN (NEW.debit_line_id, NEW.credit_line_id) ORDER BY line_id FOR UPDATE;
    SELECT * INTO d FROM finance_open_items WHERE line_id = NEW.debit_line_id;
    SELECT * INTO c FROM finance_open_items WHERE line_id = NEW.credit_line_id;
    IF d.side <> 'debit' OR c.side <> 'credit' THEN
        RAISE EXCEPTION 'a match pairs a debit line with a credit line'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'finance_matches_sides';
    END IF;
    IF d.account_id <> c.account_id
       OR d.customer_id IS DISTINCT FROM c.customer_id
       OR d.supplier_id IS DISTINCT FROM c.supplier_id THEN
        RAISE EXCEPTION 'a match stays within one account and one customer or supplier'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'finance_matches_same_partner';
    END IF;
    UPDATE finance_open_items SET balance_due = balance_due - NEW.amount, updated_at = now()
    WHERE line_id IN (NEW.debit_line_id, NEW.credit_line_id);
    RETURN NULL;
END;
$$;

CREATE TRIGGER finance_matches_apply AFTER INSERT ON finance_matches
    FOR EACH ROW EXECUTE FUNCTION apply_finance_match();

-- A match is never deleted or edited; it can only be undone once, which restores both balances.
CREATE FUNCTION undo_finance_match() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.undone_at IS NOT NULL
       OR NEW.undone_at IS NULL
       OR (NEW.id, NEW.organization_id, NEW.debit_line_id, NEW.credit_line_id, NEW.amount,
           NEW.matched_by, NEW.matched_at, NEW.session_id, NEW.request_id)
          IS DISTINCT FROM
          (OLD.id, OLD.organization_id, OLD.debit_line_id, OLD.credit_line_id, OLD.amount,
           OLD.matched_by, OLD.matched_at, OLD.session_id, OLD.request_id) THEN
        RAISE EXCEPTION 'a match is only ever undone, once'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'finance_matches_fixed';
    END IF;
    PERFORM 1 FROM finance_open_items
    WHERE line_id IN (OLD.debit_line_id, OLD.credit_line_id) ORDER BY line_id FOR UPDATE;
    UPDATE finance_open_items SET balance_due = balance_due + OLD.amount, updated_at = now()
    WHERE line_id IN (OLD.debit_line_id, OLD.credit_line_id);
    RETURN NEW;
END;
$$;

CREATE TRIGGER finance_matches_undo BEFORE UPDATE ON finance_matches
    FOR EACH ROW EXECUTE FUNCTION undo_finance_match();
CREATE TRIGGER finance_matches_not_deleted BEFORE DELETE ON finance_matches
    FOR EACH ROW EXECUTE FUNCTION guard_finance_ledger();
CREATE TRIGGER finance_matches_not_truncated BEFORE TRUNCATE ON finance_matches
    FOR EACH STATEMENT EXECUTE FUNCTION guard_finance_ledger();

-- An entry is reversed only once nothing else is matched to it: undo its payments first.
-- Matches between the entry and its own reversal are fine (that is how a reversal settles).
CREATE FUNCTION check_finance_reversal_unmatched() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.reverses_entry_id IS NOT NULL AND EXISTS (
            SELECT 1 FROM finance_matches m
            JOIN finance_lines original ON original.id IN (m.debit_line_id, m.credit_line_id)
            JOIN finance_lines other
                ON other.id IN (m.debit_line_id, m.credit_line_id) AND other.id <> original.id
            WHERE m.undone_at IS NULL
              AND original.entry_id = NEW.reverses_entry_id
              AND other.entry_id <> NEW.id) THEN
        RAISE EXCEPTION 'an entry with matched payments is unmatched before it is reversed'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'finance_entries_reversal_unmatched';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER finance_entries_reversal_unmatched AFTER INSERT ON finance_entries
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION check_finance_reversal_unmatched();

-- Reconciliation: every open item whose balance due differs from its amount minus its live
-- matches (none, when all is well).
CREATE FUNCTION finance_open_item_differences(org uuid)
    RETURNS TABLE (line_id uuid, amount numeric, matched numeric, balance_due numeric)
    LANGUAGE sql STABLE AS $$
    SELECT o.line_id, o.amount, coalesce(m.total, 0), o.balance_due
    FROM finance_open_items o
    LEFT JOIN (SELECT line, sum(amount) AS total
               FROM (SELECT debit_line_id AS line, amount FROM finance_matches
                     WHERE organization_id = org AND undone_at IS NULL
                     UNION ALL
                     SELECT credit_line_id, amount FROM finance_matches
                     WHERE organization_id = org AND undone_at IS NULL) x
               GROUP BY line) m ON m.line = o.line_id
    WHERE o.organization_id = org AND o.balance_due <> o.amount - coalesce(m.total, 0)
$$;
