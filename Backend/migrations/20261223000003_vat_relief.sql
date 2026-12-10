-- Finance gaps G4: VAT bad-debt relief on posted write-offs (ADR 0017 note; VAT Act 2013 s.31).
--
-- * A write-off posts the gross to 6100 Bad debts. Finance (`finance.manage`) then asks for
--   relief of the VAT in what was written off, on one of two grounds: every invoice is older
--   than the setting's `relief_years` (default 3), or the customer is insolvent (a note naming
--   the evidence, and at least one evidence file on the write-off). The grounds are taken as
--   alternatives (accountant to confirm).
-- * The VAT per invoice is the invoice's VAT times the written-off share of its gross, in
--   cents; opening invoices carry no VAT breakdown, so none.
-- * The director (`finance.approve`, never the requester) approves: VR-YYYY-NNNNN posts in the
--   Adjustments journal Dr 2215 VAT bad-debt relief / Cr 6100 Bad debts. Or rejects, with a
--   comment; the requester withdraws while it waits.
-- * KRA's answer: refunded (Dr the money journal's account / Cr 2215, in that journal) or
--   refused (the relief entry is reversed). Both are recorded once.
-- * A write-off with a live claim (requested, claimed or refunded) is never reversed.
-- * Nothing is deleted.

CREATE TYPE vat_relief_status AS ENUM
    ('requested', 'claimed', 'rejected', 'withdrawn', 'refunded', 'refused');

CREATE TABLE vat_relief_claims (
    id                uuid              PRIMARY KEY,
    organization_id   uuid              NOT NULL REFERENCES organizations (id),
    write_off_id      uuid              NOT NULL,
    ground            text              NOT NULL CHECK (ground IN ('age', 'insolvency')),
    note              text              CHECK (note IS NULL OR length(btrim(note)) BETWEEN 1 AND 1000),
    amount            numeric           NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    status            vat_relief_status NOT NULL DEFAULT 'requested',
    requested_by      uuid              NOT NULL REFERENCES users (id),
    requested_at      timestamptz       NOT NULL DEFAULT now(),
    decided_by        uuid              REFERENCES users (id),
    decided_at        timestamptz,
    decision_comment  text              CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    year              smallint,
    number            bigint            CHECK (number > 0),
    entry_id          uuid,
    outcome_by        uuid              REFERENCES users (id),
    outcome_at        timestamptz,
    outcome_note      text              CHECK (outcome_note IS NULL OR length(btrim(outcome_note)) BETWEEN 1 AND 500),
    outcome_entry_id  uuid,
    version           integer           NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, year, number),
    FOREIGN KEY (organization_id, write_off_id) REFERENCES write_offs (organization_id, id),
    FOREIGN KEY (organization_id, entry_id) REFERENCES finance_entries (organization_id, id),
    FOREIGN KEY (organization_id, outcome_entry_id) REFERENCES finance_entries (organization_id, id),
    CONSTRAINT vat_relief_insolvency_note CHECK (ground <> 'insolvency' OR note IS NOT NULL),
    CONSTRAINT vat_relief_posted CHECK (
        (status IN ('claimed', 'refunded', 'refused'))
            = (year IS NOT NULL AND number IS NOT NULL AND entry_id IS NOT NULL)),
    CONSTRAINT vat_relief_decided CHECK (
        (status = 'requested') = (decided_by IS NULL AND decided_at IS NULL)),
    CONSTRAINT vat_relief_rejected CHECK (status <> 'rejected' OR decision_comment IS NOT NULL),
    CONSTRAINT vat_relief_outcome CHECK (
        (status IN ('refunded', 'refused'))
            = (outcome_at IS NOT NULL AND outcome_entry_id IS NOT NULL)),
    -- Four eyes: whoever asked never approves.
    CONSTRAINT vat_relief_four_eyes CHECK (
        status NOT IN ('claimed', 'refunded', 'refused', 'rejected') OR decided_by <> requested_by)
);

-- One live claim per write-off.
CREATE UNIQUE INDEX vat_relief_live_idx ON vat_relief_claims (write_off_id)
    WHERE status IN ('requested', 'claimed', 'refunded');
CREATE INDEX vat_relief_requested_idx ON vat_relief_claims (organization_id, requested_at)
    WHERE status = 'requested';

-- The VAT per written-off invoice, as worked out at the request.
CREATE TABLE vat_relief_lines (
    claim_id        uuid     NOT NULL REFERENCES vat_relief_claims (id),
    line_no         smallint NOT NULL CHECK (line_no BETWEEN 1 AND 200),
    document        text     NOT NULL CHECK (length(btrim(document)) BETWEEN 1 AND 100),
    invoice_date    date     NOT NULL,
    invoice_gross   numeric  NOT NULL CHECK (invoice_gross > 0),
    invoice_vat     numeric  NOT NULL CHECK (invoice_vat >= 0),
    written_off     numeric  NOT NULL CHECK (written_off > 0),
    vat             numeric  NOT NULL CHECK (vat >= 0 AND scale(vat) <= 2),
    PRIMARY KEY (claim_id, line_no)
);

CREATE TRIGGER vat_relief_lines_fixed BEFORE UPDATE OR DELETE ON vat_relief_lines
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- A claim moves forward only: requested → claimed | rejected | withdrawn; claimed → refunded |
-- refused. Never deleted.
CREATE FUNCTION guard_vat_relief() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'VAT relief claims are never deleted'
            USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'vat_relief_fixed';
    END IF;
    -- The refusal names who recorded it and why, once, after the ledger's trigger marked it.
    IF OLD.status = 'refused' AND NEW.status = 'refused' AND OLD.outcome_by IS NULL
       AND NEW.outcome_by IS NOT NULL
       AND (NEW.entry_id, NEW.amount, NEW.outcome_entry_id, NEW.outcome_at)
           IS NOT DISTINCT FROM (OLD.entry_id, OLD.amount, OLD.outcome_entry_id, OLD.outcome_at) THEN
        RETURN NEW;
    END IF;
    IF (OLD.status = 'requested' AND NEW.status IN ('claimed', 'rejected', 'withdrawn'))
       OR (OLD.status = 'claimed' AND NEW.status IN ('refunded', 'refused')) THEN
        IF (NEW.write_off_id, NEW.ground, NEW.amount, NEW.requested_by, NEW.requested_at)
           IS DISTINCT FROM (OLD.write_off_id, OLD.ground, OLD.amount, OLD.requested_by, OLD.requested_at) THEN
            RAISE EXCEPTION 'a VAT relief claim keeps what was asked'
                USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'vat_relief_fixed';
        END IF;
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a % VAT relief claim does not become %', OLD.status, NEW.status
        USING ERRCODE = 'insufficient_privilege', CONSTRAINT = 'vat_relief_fixed';
END;
$$;

CREATE TRIGGER vat_relief_guard BEFORE UPDATE OR DELETE ON vat_relief_claims
    FOR EACH ROW EXECUTE FUNCTION guard_vat_relief();

-- Reversing the relief entry (KRA refused, or from the journal) marks a claimed claim refused.
-- Reversing a write-off's entry while a claim on it is live is refused.
CREATE FUNCTION reverse_vat_relief() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM write_offs w JOIN vat_relief_claims v ON v.write_off_id = w.id
               WHERE w.entry_id = NEW.reverses_entry_id AND w.organization_id = NEW.organization_id
                 AND v.status IN ('requested', 'claimed', 'refunded')) THEN
        RAISE EXCEPTION 'the write-off has a live VAT relief claim'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'vat_relief_live';
    END IF;
    IF EXISTS (SELECT 1 FROM vat_relief_claims
               WHERE entry_id = NEW.reverses_entry_id AND organization_id = NEW.organization_id
                 AND status = 'refunded') THEN
        RAISE EXCEPTION 'a refunded VAT relief is not reversed'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'vat_relief_live';
    END IF;
    UPDATE vat_relief_claims SET status = 'refused', outcome_at = now(),
                                 outcome_entry_id = NEW.id, version = version + 1
     WHERE entry_id = NEW.reverses_entry_id AND organization_id = NEW.organization_id
       AND status = 'claimed';
    RETURN NULL;
END;
$$;

CREATE TRIGGER finance_entries_reverse_vat_relief AFTER INSERT ON finance_entries
    FOR EACH ROW WHEN (NEW.reverses_entry_id IS NOT NULL)
    EXECUTE FUNCTION reverse_vat_relief();

-- Evidence may be added to a posted write-off while a relief claim on it waits (insolvency).
