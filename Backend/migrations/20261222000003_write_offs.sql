-- Finance phase 8.4 (plan `finance`, rule 5; gate Q2, Q3): writing off bad debts.
--
-- * Finance (`finance.manage`) requests a write-off of one customer's open invoices, each up to
--   what is still due, with a reason and evidence (up to 5 files: PDF, JPEG or PNG, 10 MiB
--   each); collections staff suggest one by a note. The director (`finance.approve`) approves
--   or rejects it with a comment, never the requester (enforced here too); the requester may
--   withdraw it while it waits.
-- * Approval posts WO-YYYY-NNNNN in the Adjustments journal on the day: Dr 6100 Bad debts
--   (the gross, Q2: VAT relief is claimed later by adjustment), Cr 1100 Receivables per invoice,
--   each credit matched to its invoice. The amounts are checked again against what is due under
--   the open items' lock; a closed month refuses it (`PERIOD_CLOSED`).
-- * A posted write-off never changes; it is undone only by reversal, which re-opens the
--   invoices. Nothing is deleted.
-- * Account 2215 (VAT bad-debt relief) is seeded for the later `claim_relief` setting.

CREATE FUNCTION seed_finance_write_offs(org uuid) RETURNS void LANGUAGE sql AS $$
    INSERT INTO finance_accounts (id, organization_id, code, name, kind) VALUES
        (gen_random_uuid(), org, '6100', 'Bad debts', 'expense'),
        (gen_random_uuid(), org, '2215', 'VAT bad-debt relief', 'tax')
    ON CONFLICT (organization_id, code) DO NOTHING;
$$;

CREATE OR REPLACE FUNCTION seed_finance_for_new_organization() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM seed_finance_defaults(NEW.id);
    PERFORM seed_finance_sales_credits(NEW.id);
    PERFORM seed_finance_write_offs(NEW.id);
    RETURN NEW;
END;
$$;

SELECT seed_finance_write_offs(id) FROM organizations;

CREATE TYPE write_off_status AS ENUM ('requested', 'posted', 'rejected', 'withdrawn', 'reversed');

CREATE TABLE write_offs (
    id               uuid             PRIMARY KEY,
    organization_id  uuid             NOT NULL REFERENCES organizations (id),
    customer_id      uuid             NOT NULL,
    -- The branch the entry posts at: the first invoice's.
    branch_id        uuid             NOT NULL,
    reason           text             NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 1000),
    amount           numeric          NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    status           write_off_status NOT NULL DEFAULT 'requested',
    requested_by     uuid             NOT NULL REFERENCES users (id),
    requested_at     timestamptz      NOT NULL DEFAULT now(),
    decided_by       uuid             REFERENCES users (id),
    decided_at       timestamptz,
    decision_comment text             CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    -- Set when posted.
    write_off_date   date,
    year             smallint,
    number           bigint           CHECK (number > 0),
    entry_id         uuid,
    reversed_by      uuid             REFERENCES users (id),
    reversed_at      timestamptz,
    reverse_reason   text             CHECK (reverse_reason IS NULL OR length(btrim(reverse_reason)) BETWEEN 1 AND 500),
    reversal_entry_id uuid,
    version          integer          NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, year, number),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, entry_id) REFERENCES finance_entries (organization_id, id),
    FOREIGN KEY (organization_id, reversal_entry_id) REFERENCES finance_entries (organization_id, id),
    CONSTRAINT write_offs_posted CHECK (
        (status IN ('posted', 'reversed')) = (write_off_date IS NOT NULL AND year IS NOT NULL
                                              AND number IS NOT NULL AND entry_id IS NOT NULL)),
    CONSTRAINT write_offs_year CHECK (year IS NULL OR year = extract(year FROM write_off_date)),
    CONSTRAINT write_offs_decided CHECK (
        (status IN ('posted', 'reversed', 'rejected', 'withdrawn'))
            = (decided_by IS NOT NULL AND decided_at IS NOT NULL)),
    CONSTRAINT write_offs_rejected CHECK (status <> 'rejected' OR decision_comment IS NOT NULL),
    CONSTRAINT write_offs_reversed CHECK ((status = 'reversed') = (reversed_at IS NOT NULL)),
    -- Four eyes: whoever asked never approves (Q3).
    CONSTRAINT write_offs_four_eyes CHECK (
        status NOT IN ('posted', 'reversed', 'rejected') OR decided_by <> requested_by)
);

CREATE INDEX write_offs_customer_idx ON write_offs (organization_id, customer_id, requested_at DESC);
CREATE INDEX write_offs_requested_idx ON write_offs (organization_id, requested_at)
    WHERE status = 'requested';

-- One line per invoice written off: its receivable line and the amount.
CREATE TABLE write_off_lines (
    write_off_id    uuid    NOT NULL REFERENCES write_offs (id),
    line_no         smallint NOT NULL CHECK (line_no BETWEEN 1 AND 200),
    organization_id uuid    NOT NULL,
    debit_line_id   uuid    NOT NULL,
    -- INV-2026-00141, an opening invoice's number or the entry's code, as at the request.
    document        text    NOT NULL CHECK (length(btrim(document)) BETWEEN 1 AND 100),
    amount          numeric NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    -- The write-off's credit on Receivables, once posted.
    credit_line_id  uuid,
    PRIMARY KEY (write_off_id, line_no),
    UNIQUE (write_off_id, debit_line_id),
    FOREIGN KEY (organization_id, debit_line_id) REFERENCES finance_lines (organization_id, id),
    FOREIGN KEY (organization_id, credit_line_id) REFERENCES finance_lines (organization_id, id)
);

-- Evidence: what shows the debt is lost (a letter, a court paper, a photo). At most 5 per
-- write-off (the store checks under the write-off's lock).
CREATE TABLE write_off_evidence (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    write_off_id    uuid        NOT NULL,
    file_name       text        NOT NULL CHECK (length(btrim(file_name)) BETWEEN 1 AND 200),
    content_type    text        NOT NULL CHECK (content_type IN ('application/pdf', 'image/jpeg', 'image/png')),
    size_bytes      integer     NOT NULL CHECK (size_bytes BETWEEN 1 AND 10485760),
    body            bytea       NOT NULL CHECK (octet_length(body) = size_bytes),
    uploaded_by     uuid        NOT NULL REFERENCES users (id),
    uploaded_at     timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, write_off_id) REFERENCES write_offs (organization_id, id)
);

CREATE INDEX write_off_evidence_idx ON write_off_evidence (write_off_id, uploaded_at);

-- A posted write-off never changes but to be reversed; lines and evidence of a decided
-- write-off never change; nothing is deleted.
CREATE FUNCTION guard_write_offs() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'write-offs are never deleted'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'write_offs_fixed';
    END IF;
    -- The write-off's own reversal names who reversed it and why, once.
    IF OLD.status = 'reversed' AND NEW.status = 'reversed' AND OLD.reversed_by IS NULL
       AND NEW.reversed_by IS NOT NULL AND NEW.reverse_reason IS NOT NULL
       AND (NEW.entry_id, NEW.amount, NEW.reversal_entry_id, NEW.reversed_at)
           IS NOT DISTINCT FROM (OLD.entry_id, OLD.amount, OLD.reversal_entry_id, OLD.reversed_at) THEN
        RETURN NEW;
    END IF;
    IF OLD.status IN ('rejected', 'withdrawn', 'reversed')
       OR (OLD.status = 'posted' AND NEW.status <> 'reversed') THEN
        RAISE EXCEPTION 'a % write-off does not change', OLD.status
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'write_offs_fixed';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER write_offs_guard BEFORE UPDATE OR DELETE ON write_offs
    FOR EACH ROW EXECUTE FUNCTION guard_write_offs();

CREATE FUNCTION guard_write_off_children() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'write-off lines and evidence are never deleted'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'write_offs_fixed';
    END IF;
    -- Only the posting fills a line's credit line, once.
    IF TG_TABLE_NAME = 'write_off_lines'
       AND OLD.credit_line_id IS NULL AND NEW.credit_line_id IS NOT NULL
       AND (OLD.write_off_id, OLD.line_no, OLD.debit_line_id, OLD.amount, OLD.document)
           = (NEW.write_off_id, NEW.line_no, NEW.debit_line_id, NEW.amount, NEW.document) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'write-off lines and evidence do not change'
        USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'write_offs_fixed';
END;
$$;

CREATE TRIGGER write_off_lines_guard BEFORE UPDATE OR DELETE ON write_off_lines
    FOR EACH ROW EXECUTE FUNCTION guard_write_off_children();
CREATE TRIGGER write_off_evidence_guard BEFORE UPDATE OR DELETE ON write_off_evidence
    FOR EACH ROW EXECUTE FUNCTION guard_write_off_children();

-- Reversing a posted write-off's entry (by the write-off's reversal or the journal's) marks it
-- reversed; the invoices are open again.
CREATE FUNCTION reverse_write_off() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE write_offs SET status = 'reversed', reversed_at = now(),
                          reversal_entry_id = NEW.id, version = version + 1
     WHERE entry_id = NEW.reverses_entry_id AND organization_id = NEW.organization_id
       AND status = 'posted';
    RETURN NULL;
END;
$$;

CREATE TRIGGER finance_entries_reverse_write_off AFTER INSERT ON finance_entries
    FOR EACH ROW WHEN (NEW.reverses_entry_id IS NOT NULL)
    EXECUTE FUNCTION reverse_write_off();
