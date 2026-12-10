-- Finance phase 7.5 (plan `finance`, rule 8, gate Q2): credit notes against one issued sales
-- invoice.
--
-- * Reasons: price_correction | damage | short_delivery (returns come later).
-- * Who raises (application): a finance officer (`finance.manage`) for any reason; a sales
--   supervisor (`finance.credit_note.raise`, new, branch-scoped at the invoice's site) for
--   damage or short_delivery only. The director (`finance.approve`) approves every one, never
--   the maker: enforced here too.
-- * Lines point at invoice lines and freeze the line's tax code and rate. Per invoice line,
--   what live notes credit (draft, awaiting approval, sent back or posted) never passes what
--   was invoiced: quantity and net both (trigger below; the store also holds the invoice row
--   lock while it checks).
-- * Numbered CN-YYYY-NNNNN when posted (the approval posts it): Dr 4090 Sales credits (net)
--   and VAT output (vat), Cr 1100 Receivables (gross, the customer). The receivable credit is
--   matched to the invoice's open line up to what is still due; the rest stays on account.
-- * Statuses: draft → awaiting_approval → posted | sent_back (edit and submit again) |
--   cancelled. Posted and cancelled notes never change; nothing is deleted.

INSERT INTO permissions (code, scope, description) VALUES
    ('finance.credit_note.raise', 'branch',
     'Raise credit notes for damage or short delivery on invoices of your branch (approved by the director)')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('sales_supervisor', 'finance.credit_note.raise')
ON CONFLICT DO NOTHING;

CREATE TYPE credit_note_reason AS ENUM ('price_correction', 'damage', 'short_delivery');
CREATE TYPE credit_note_status AS ENUM (
    'draft', 'awaiting_approval', 'sent_back', 'posted', 'cancelled');

CREATE TABLE credit_notes (
    id               uuid               PRIMARY KEY,
    organization_id  uuid               NOT NULL REFERENCES organizations (id),
    invoice_id       uuid               NOT NULL,
    customer_id      uuid               NOT NULL,
    site_id          uuid               NOT NULL,
    reason           credit_note_reason NOT NULL,
    note             text               NOT NULL CHECK (length(btrim(note)) BETWEEN 1 AND 1000),
    net              numeric            NOT NULL CHECK (net > 0 AND scale(net) <= 2 AND net < 1e12),
    vat              numeric            NOT NULL CHECK (vat >= 0 AND scale(vat) <= 2),
    gross            numeric            NOT NULL CHECK (gross = net + vat),
    status           credit_note_status NOT NULL DEFAULT 'draft',
    created_by       uuid               NOT NULL REFERENCES users (id),
    created_at       timestamptz        NOT NULL DEFAULT now(),
    submitted_at     timestamptz,
    decided_by       uuid               REFERENCES users (id),
    decided_at       timestamptz,
    decision_comment text               CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    -- Set when posted.
    credit_date      date,
    year             smallint,
    number           bigint             CHECK (number > 0),
    entry_id         uuid               REFERENCES finance_entries (id),
    -- What was matched to the invoice's open line; the rest of the gross is on account.
    applied          numeric            CHECK (applied IS NULL OR (applied >= 0 AND applied <= gross)),
    cancelled_by     uuid               REFERENCES users (id),
    cancelled_at     timestamptz,
    cancel_reason    text               CHECK (cancel_reason IS NULL OR length(btrim(cancel_reason)) BETWEEN 1 AND 500),
    version          integer            NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, year, number),
    FOREIGN KEY (organization_id, invoice_id) REFERENCES sales_invoices (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, site_id) REFERENCES branches (organization_id, id),
    CONSTRAINT credit_notes_posted CHECK (
        (status = 'posted') = (credit_date IS NOT NULL AND year IS NOT NULL AND number IS NOT NULL
                               AND entry_id IS NOT NULL AND applied IS NOT NULL)),
    CONSTRAINT credit_notes_year CHECK (year IS NULL OR year = extract(year FROM credit_date)),
    CONSTRAINT credit_notes_decided CHECK (
        (status IN ('posted', 'sent_back')) = (decided_by IS NOT NULL AND decided_at IS NOT NULL)),
    CONSTRAINT credit_notes_sent_back CHECK (status <> 'sent_back' OR decision_comment IS NOT NULL),
    CONSTRAINT credit_notes_submitted CHECK (status <> 'awaiting_approval' OR submitted_at IS NOT NULL),
    -- Four eyes: whoever raised it never approves it.
    CONSTRAINT credit_notes_four_eyes CHECK (status <> 'posted' OR decided_by <> created_by),
    CONSTRAINT credit_notes_cancelled CHECK (
        (status = 'cancelled') = (cancelled_by IS NOT NULL AND cancelled_at IS NOT NULL
                                  AND cancel_reason IS NOT NULL))
);

CREATE INDEX credit_notes_list_idx ON credit_notes (organization_id, status, created_at DESC);
CREATE INDEX credit_notes_invoice_idx ON credit_notes (invoice_id);

CREATE TABLE credit_note_lines (
    credit_note_id  uuid     NOT NULL REFERENCES credit_notes (id),
    line_no         smallint NOT NULL CHECK (line_no BETWEEN 1 AND 500),
    organization_id uuid     NOT NULL,
    invoice_id      uuid     NOT NULL,
    invoice_line_no smallint NOT NULL,
    -- Units credited (damage, short delivery); 0 for a price correction.
    quantity        bigint   NOT NULL CHECK (quantity >= 0),
    net             numeric  NOT NULL CHECK (net > 0 AND scale(net) <= 2),
    vat             numeric  NOT NULL CHECK (vat >= 0 AND scale(vat) <= 2),
    gross           numeric  NOT NULL CHECK (gross = net + vat),
    -- Frozen from the invoice line.
    tax_code        text     NOT NULL,
    tax_kind        text     NOT NULL CHECK (tax_kind IN ('vat_standard', 'vat_zero', 'vat_exempt')),
    tax_rate        numeric,
    PRIMARY KEY (credit_note_id, line_no),
    UNIQUE (credit_note_id, invoice_line_no),
    FOREIGN KEY (invoice_id, invoice_line_no) REFERENCES sales_invoice_lines (invoice_id, line_no),
    CONSTRAINT credit_note_lines_rate CHECK ((tax_kind = 'vat_exempt') = (tax_rate IS NULL))
);

-- Never credit more than was invoiced, per invoice line, over every live note.
CREATE FUNCTION credit_note_lines_within() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    invoiced_qty bigint;
    invoiced_net numeric;
    credited_qty bigint;
    credited_net numeric;
BEGIN
    SELECT quantity, net INTO invoiced_qty, invoiced_net
      FROM sales_invoice_lines WHERE invoice_id = NEW.invoice_id AND line_no = NEW.invoice_line_no;
    SELECT COALESCE(sum(l.quantity), 0), COALESCE(sum(l.net), 0) INTO credited_qty, credited_net
      FROM credit_note_lines l JOIN credit_notes n ON n.id = l.credit_note_id
     WHERE l.invoice_id = NEW.invoice_id AND l.invoice_line_no = NEW.invoice_line_no
       AND n.status <> 'cancelled';
    IF credited_qty > invoiced_qty OR credited_net > invoiced_net THEN
        RAISE EXCEPTION 'credit notes on invoice line % pass what was invoiced', NEW.invoice_line_no
            USING ERRCODE = 'check_violation', CONSTRAINT = 'credit_note_lines_within';
    END IF;
    RETURN NULL;
END $$;

CREATE CONSTRAINT TRIGGER credit_note_lines_within AFTER INSERT ON credit_note_lines
    FOR EACH ROW EXECUTE FUNCTION credit_note_lines_within();

-- Lines change only while the note is editable (replaced as a set); never updated.
CREATE FUNCTION credit_note_lines_fixed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE' OR (SELECT status FROM credit_notes WHERE id = OLD.credit_note_id)
                           NOT IN ('draft', 'sent_back') THEN
        RAISE EXCEPTION 'credit note lines are fixed once submitted'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'credit_note_lines_fixed';
    END IF;
    RETURN OLD;
END $$;

CREATE TRIGGER credit_note_lines_fixed BEFORE UPDATE OR DELETE ON credit_note_lines
    FOR EACH ROW EXECUTE FUNCTION credit_note_lines_fixed();

-- A posted or cancelled note never changes; no note is deleted.
CREATE FUNCTION credit_notes_fixed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' OR OLD.status IN ('posted', 'cancelled') THEN
        RAISE EXCEPTION 'a % credit note can''t change', OLD.status
            USING ERRCODE = 'check_violation', CONSTRAINT = 'credit_notes_fixed';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER credit_notes_fixed BEFORE UPDATE OR DELETE ON credit_notes
    FOR EACH ROW EXECUTE FUNCTION credit_notes_fixed();
