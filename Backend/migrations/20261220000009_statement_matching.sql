-- M-Pesa and bank statement matching, and the cheque register (plan `finance` phase 6;
-- designs F7, F8).
--
-- A statement file is imported into the M-Pesa or a bank journal; each line is kept once
-- (reference, date and amount per journal). A line is matched when a customer payment stands
-- for it (recorded from the line, or recorded earlier by hand with the same reference), set
-- aside with a reason when it is no customer's money, or bounced when it returns a cheque.

CREATE TYPE statement_source AS ENUM ('mpesa', 'bank');
CREATE TYPE statement_line_status AS ENUM ('unmatched', 'suggested', 'matched', 'bounced', 'set_aside');

CREATE TABLE statement_imports (
    id              uuid             PRIMARY KEY,
    organization_id uuid             NOT NULL REFERENCES organizations (id),
    source          statement_source NOT NULL,
    journal_id      uuid             NOT NULL,
    file_name       text             NOT NULL CHECK (length(btrim(file_name)) BETWEEN 1 AND 255),
    file_sha256     text             NOT NULL CHECK (file_sha256 ~ '^[0-9a-f]{64}$'),
    -- Lines read, new, and already imported (skipped); rows that could not be read.
    lines_read      integer          NOT NULL CHECK (lines_read >= 0),
    lines_new       integer          NOT NULL CHECK (lines_new >= 0),
    lines_skipped   integer          NOT NULL CHECK (lines_skipped >= 0),
    rows_unreadable jsonb            NOT NULL DEFAULT '[]',
    imported_by     uuid             NOT NULL REFERENCES users (id),
    imported_at     timestamptz      NOT NULL DEFAULT now(),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, journal_id) REFERENCES finance_journals (organization_id, id),
    CONSTRAINT statement_imports_counts CHECK (lines_new + lines_skipped = lines_read)
);

CREATE INDEX statement_imports_recent_idx
    ON statement_imports (organization_id, journal_id, imported_at DESC);

CREATE TABLE statement_lines (
    id                uuid                  PRIMARY KEY,
    organization_id   uuid                  NOT NULL,
    import_id         uuid                  NOT NULL,
    journal_id        uuid                  NOT NULL,
    source            statement_source      NOT NULL,
    row_no            integer               NOT NULL CHECK (row_no > 0),
    line_date         date                  NOT NULL,
    line_time         time,
    -- The M-Pesa receipt or the bank's reference.
    reference         text                  NOT NULL CHECK (length(btrim(reference)) BETWEEN 1 AND 100),
    details           text                  CHECK (details IS NULL OR length(details) <= 500),
    payer_phone       text                  CHECK (payer_phone ~ '^\+254[17][0-9]{8}$'),
    payer_name        text                  CHECK (payer_name IS NULL OR length(btrim(payer_name)) BETWEEN 1 AND 200),
    account_ref       text                  CHECK (account_ref IS NULL OR length(btrim(account_ref)) BETWEEN 1 AND 100),
    -- Money in above zero, money out below.
    amount            numeric               NOT NULL CHECK (amount <> 0 AND scale(amount) <= 2 AND abs(amount) < 1e12),
    status            statement_line_status NOT NULL DEFAULT 'unmatched',
    -- The customer a suggestion or a match is for.
    customer_id       uuid,
    -- Why it was suggested or matched: reference, account_ref, code_in_details, phone, name,
    -- bounce; and how sure, in percent.
    match_reason      text                  CHECK (match_reason IN
                          ('reference', 'account_ref', 'code_in_details', 'phone', 'name', 'bounce', 'by_hand')),
    confidence        smallint              CHECK (confidence BETWEEN 0 AND 100),
    -- The payment that stands for the line (matched), or the cheque it returns (bounce).
    payment_id        uuid,
    set_aside_reason  text                  CHECK (set_aside_reason IS NULL OR length(btrim(set_aside_reason)) BETWEEN 1 AND 500),
    decided_by        uuid                  REFERENCES users (id),
    decided_at        timestamptz,
    version           integer               NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, import_id) REFERENCES statement_imports (organization_id, id),
    FOREIGN KEY (organization_id, journal_id) REFERENCES finance_journals (organization_id, id),
    FOREIGN KEY (organization_id, customer_id) REFERENCES customers (organization_id, id),
    FOREIGN KEY (organization_id, payment_id) REFERENCES customer_payments (organization_id, id),
    CONSTRAINT statement_lines_matched CHECK (
        status NOT IN ('matched', 'bounced') OR (payment_id IS NOT NULL AND customer_id IS NOT NULL)),
    CONSTRAINT statement_lines_set_aside CHECK ((status = 'set_aside') = (set_aside_reason IS NOT NULL)),
    CONSTRAINT statement_lines_decided CHECK ((decided_by IS NULL) = (decided_at IS NULL))
);

-- A line is imported once: overlapping statements skip what is already in.
CREATE UNIQUE INDEX statement_lines_once
    ON statement_lines (organization_id, journal_id, upper(btrim(reference)), line_date, amount);
CREATE INDEX statement_lines_queue_idx
    ON statement_lines (organization_id, journal_id, status, line_date DESC);
CREATE INDEX statement_lines_import_idx ON statement_lines (organization_id, import_id, row_no);
-- One statement line per payment.
CREATE UNIQUE INDEX statement_lines_payment_once
    ON statement_lines (payment_id) WHERE status = 'matched';

CREATE TRIGGER statement_imports_no_delete BEFORE DELETE ON statement_imports
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();
CREATE TRIGGER statement_lines_no_delete BEFORE DELETE ON statement_lines
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

-- The cheque register: a cheque payment is received, then banked, then cleared; a bounced
-- cheque is a reversed one. The dates change without changing the payment as recorded.
ALTER TABLE customer_payments
    ADD COLUMN banked_on  date,
    ADD COLUMN cleared_on date,
    ADD CONSTRAINT customer_payments_cheque_steps CHECK (
        (banked_on IS NULL AND cleared_on IS NULL)
        OR (method = 'cheque' AND banked_on IS NOT NULL
            AND (cleared_on IS NULL OR cleared_on >= banked_on)));

CREATE INDEX customer_payments_cheques_idx
    ON customer_payments (organization_id, payment_date DESC) WHERE method = 'cheque';
