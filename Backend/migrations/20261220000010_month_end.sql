-- Month-end close, manual adjustments and the journal export (plan `finance` phase 9; designs
-- A1, A2, J3, X1f).
--
-- A1: finance asks to close a month once its checks pass; the director closes it (never who
-- asked) or sends it back; a closed month takes no posting (the ledger's trigger) until the
-- director re-opens it with a reason. Every step is kept.
-- J3: finance sends a balanced adjustment for approval; the director approves it (never its
-- maker) or sends it back with a reason; finance posts the approved adjustment in the
-- Adjustments journal (never whoever approved it: the ledger keeps both people).
-- A2: each journal export of a month is kept, with its totals and the file's fingerprint.

ALTER TABLE finance_periods
    ADD COLUMN requested_by uuid REFERENCES users (id),
    ADD COLUMN requested_at timestamptz,
    ADD COLUMN version      integer NOT NULL DEFAULT 1 CHECK (version > 0),
    ADD CONSTRAINT finance_periods_requested CHECK (
        (status = 'closing') = (requested_by IS NOT NULL AND requested_at IS NOT NULL));

CREATE TABLE finance_period_events (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL,
    month           date        NOT NULL,
    action          text        NOT NULL CHECK (action IN ('close_requested', 'closed', 'sent_back', 'reopened')),
    by_user         uuid        NOT NULL REFERENCES users (id),
    at              timestamptz NOT NULL DEFAULT now(),
    comment         text        CHECK (comment IS NULL OR length(btrim(comment)) BETWEEN 1 AND 500),
    FOREIGN KEY (organization_id, month) REFERENCES finance_periods (organization_id, month),
    CONSTRAINT finance_period_events_reason CHECK (
        action NOT IN ('sent_back', 'reopened') OR comment IS NOT NULL)
);

CREATE INDEX finance_period_events_month_idx
    ON finance_period_events (organization_id, month, at);
CREATE TRIGGER finance_period_events_no_delete BEFORE DELETE ON finance_period_events
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER finance_period_events_no_update BEFORE UPDATE ON finance_period_events
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- ---------------------------------------------------------------------------
-- J3: manual adjustments (MA-2026-00001), posted in the Adjustments journal once approved.
-- ---------------------------------------------------------------------------

CREATE TYPE manual_adjustment_status AS ENUM ('awaiting_approval', 'approved', 'posted', 'rejected', 'cancelled');

CREATE TABLE manual_adjustments (
    id                uuid                     PRIMARY KEY,
    organization_id   uuid                     NOT NULL REFERENCES organizations (id),
    year              smallint                 NOT NULL,
    number            bigint                   NOT NULL CHECK (number > 0),
    branch_id         uuid                     NOT NULL,
    entry_date        date                     NOT NULL,
    description       text                     NOT NULL CHECK (length(btrim(description)) BETWEEN 1 AND 500),
    -- The statement line it explains (a charge set aside on M-Pesa or bank matching).
    statement_line_id uuid,
    total             numeric                  NOT NULL CHECK (total > 0 AND scale(total) <= 2 AND total < 1e12),
    status            manual_adjustment_status NOT NULL DEFAULT 'awaiting_approval',
    created_by        uuid                     NOT NULL REFERENCES users (id),
    created_at        timestamptz              NOT NULL DEFAULT now(),
    decided_by        uuid                     REFERENCES users (id),
    decided_at        timestamptz,
    decision_comment  text                     CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    posted_by         uuid                     REFERENCES users (id),
    posted_at         timestamptz,
    entry_id          uuid,
    version           integer                  NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    UNIQUE (organization_id, year, number),
    FOREIGN KEY (organization_id, branch_id) REFERENCES branches (organization_id, id),
    FOREIGN KEY (organization_id, statement_line_id) REFERENCES statement_lines (organization_id, id),
    FOREIGN KEY (entry_id) REFERENCES finance_entries (id),
    CONSTRAINT manual_adjustments_year CHECK (year = extract(year FROM entry_date)),
    CONSTRAINT manual_adjustments_posted CHECK (
        (status = 'posted') = (entry_id IS NOT NULL AND posted_by IS NOT NULL AND posted_at IS NOT NULL)),
    CONSTRAINT manual_adjustments_decided CHECK (
        (status IN ('approved', 'posted', 'rejected')) = (decided_by IS NOT NULL AND decided_at IS NOT NULL)),
    CONSTRAINT manual_adjustments_rejected CHECK (status <> 'rejected' OR decision_comment IS NOT NULL),
    -- Maker-checker: whoever made it never approves it; whoever approved it never posts it.
    CONSTRAINT manual_adjustments_four_eyes CHECK (
        status NOT IN ('approved', 'posted') OR decided_by <> created_by),
    CONSTRAINT manual_adjustments_poster CHECK (status <> 'posted' OR posted_by <> decided_by)
);

CREATE INDEX manual_adjustments_list_idx
    ON manual_adjustments (organization_id, status, entry_date DESC);

CREATE TABLE manual_adjustment_lines (
    adjustment_id uuid    NOT NULL REFERENCES manual_adjustments (id),
    line_no       smallint NOT NULL CHECK (line_no BETWEEN 1 AND 200),
    account_id    uuid    NOT NULL REFERENCES finance_accounts (id),
    customer_id   uuid    REFERENCES customers (id),
    supplier_id   uuid    REFERENCES suppliers (id),
    description   text    CHECK (description IS NULL OR length(btrim(description)) BETWEEN 1 AND 500),
    side          text    NOT NULL CHECK (side IN ('debit', 'credit')),
    amount        numeric NOT NULL CHECK (amount > 0 AND scale(amount) <= 2 AND amount < 1e12),
    PRIMARY KEY (adjustment_id, line_no),
    CONSTRAINT manual_adjustment_lines_partner CHECK (customer_id IS NULL OR supplier_id IS NULL)
);

-- Lines are written with the adjustment and never change; the adjustment's status moves on.
CREATE TRIGGER manual_adjustment_lines_no_update BEFORE UPDATE ON manual_adjustment_lines
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER manual_adjustment_lines_no_delete BEFORE DELETE ON manual_adjustment_lines
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER manual_adjustments_no_delete BEFORE DELETE ON manual_adjustments
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- ---------------------------------------------------------------------------
-- A2: the journal exports of a month, kept.
-- ---------------------------------------------------------------------------

CREATE TABLE finance_exports (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    month           date        NOT NULL CHECK (extract(day FROM month) = 1),
    format          text        NOT NULL CHECK (format IN ('csv', 'xlsx')),
    period_status   finance_period_status NOT NULL,
    rows            integer     NOT NULL CHECK (rows >= 0),
    debits          numeric     NOT NULL CHECK (debits >= 0),
    credits         numeric     NOT NULL CHECK (credits >= 0),
    file_sha256     text        NOT NULL CHECK (file_sha256 ~ '^[0-9a-f]{64}$'),
    exported_by     uuid        NOT NULL REFERENCES users (id),
    exported_at     timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX finance_exports_month_idx ON finance_exports (organization_id, month, exported_at DESC);
CREATE TRIGGER finance_exports_no_delete BEFORE DELETE ON finance_exports
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER finance_exports_no_update BEFORE UPDATE ON finance_exports
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
