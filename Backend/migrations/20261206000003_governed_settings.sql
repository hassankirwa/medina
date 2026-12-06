-- Governed settings (ADR 0007), first key `pricing` (BD-04), and the approval permission for
-- prices (BD-42).
--
-- A setting is never edited in place. Each change is a proposal with a comment: drafted and
-- submitted by someone with the key's propose permission, approved or rejected with a comment
-- by someone else with its approve permission (four eyes: the drafter, any editor and the
-- submitter never decide it). The approved proposal is the setting's version from the moment
-- of approval until the next approval. Nothing is approved by a migration: until a person
-- approves the first version the setting has no value and anything needing it refuses to run.

INSERT INTO permissions (code, scope, description) VALUES
    ('pricing.approve', 'organization',
     'Approve price changes and pricing settings that someone else proposed');

-- The super administrator receives it through the trigger of migration 20261205000001.
INSERT INTO role_permissions (role_code, permission_code) VALUES
    ('finance_officer', 'pricing.approve'),
    ('director', 'pricing.approve');

CREATE TYPE setting_proposal_status AS ENUM ('draft', 'submitted', 'approved', 'rejected', 'withdrawn');

-- Next proposal number per organization and key (no gaps: a rolled-back proposal gives it back).
CREATE TABLE setting_proposal_numbers (
    organization_id uuid    NOT NULL REFERENCES organizations (id),
    key             text    NOT NULL,
    last_number     integer NOT NULL CHECK (last_number > 0),
    PRIMARY KEY (organization_id, key)
);

CREATE TABLE setting_proposals (
    id               uuid                    PRIMARY KEY,
    organization_id  uuid                    NOT NULL REFERENCES organizations (id),
    key              text                    NOT NULL CHECK (key IN ('pricing')),
    number           integer                 NOT NULL CHECK (number > 0),
    status           setting_proposal_status NOT NULL DEFAULT 'draft',
    -- The whole value, checked by the application for its key; decimals as strings.
    value            jsonb                   NOT NULL CHECK (jsonb_typeof(value) = 'object'),
    -- Why the change is proposed (required).
    comment          text                    NOT NULL CHECK (length(btrim(comment)) BETWEEN 1 AND 1000),
    created_by       uuid                    NOT NULL REFERENCES users (id),
    created_at       timestamptz             NOT NULL DEFAULT now(),
    updated_by       uuid                    NOT NULL REFERENCES users (id),
    updated_at       timestamptz             NOT NULL DEFAULT now(),
    submitted_by     uuid                    REFERENCES users (id),
    submitted_at     timestamptz,
    -- Who approved, rejected or withdrew it, when, and their comment.
    decided_by       uuid                    REFERENCES users (id),
    decided_at       timestamptz,
    decision_comment text                    CHECK (decision_comment IS NULL OR length(btrim(decision_comment)) BETWEEN 1 AND 1000),
    -- Approved: in force from this moment until the next approval.
    effective_from   timestamptz,
    -- The version in force when this one was approved.
    replaces_id      uuid,
    version          integer                 NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, key, number),
    UNIQUE (organization_id, id),
    FOREIGN KEY (organization_id, replaces_id) REFERENCES setting_proposals (organization_id, id),
    CONSTRAINT setting_proposals_submitted CHECK (
        status NOT IN ('submitted', 'approved', 'rejected')
        OR (submitted_by IS NOT NULL AND submitted_at IS NOT NULL)),
    CONSTRAINT setting_proposals_decided CHECK (
        (status IN ('approved', 'rejected', 'withdrawn')) = (decided_by IS NOT NULL AND decided_at IS NOT NULL)),
    CONSTRAINT setting_proposals_effective CHECK ((status = 'approved') = (effective_from IS NOT NULL)),
    CONSTRAINT setting_proposals_rejection_comment CHECK (status <> 'rejected' OR decision_comment IS NOT NULL),
    -- Four eyes, also held here: the drafter and the submitter never decide it.
    CONSTRAINT setting_proposals_four_eyes CHECK (
        status NOT IN ('approved', 'rejected')
        OR (decided_by <> created_by AND decided_by <> submitted_by))
);

-- One change under way per organization and key.
CREATE UNIQUE INDEX setting_proposals_one_pending
    ON setting_proposals (organization_id, key) WHERE status IN ('draft', 'submitted');
CREATE INDEX setting_proposals_effective_idx
    ON setting_proposals (organization_id, key, effective_from DESC) WHERE status = 'approved';

-- A decided or withdrawn proposal never changes; a pending one keeps its key, number and
-- drafter, and its value and comment change only while it is a draft.
CREATE FUNCTION guard_setting_proposal() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status NOT IN ('draft', 'submitted') THEN
        RAISE EXCEPTION 'a decided setting proposal never changes' USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.organization_id IS DISTINCT FROM OLD.organization_id
       OR NEW.key IS DISTINCT FROM OLD.key
       OR NEW.number IS DISTINCT FROM OLD.number
       OR NEW.created_by IS DISTINCT FROM OLD.created_by
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'a setting proposal''s key, number and drafter never change'
            USING ERRCODE = 'check_violation';
    END IF;
    IF OLD.status <> 'draft'
       AND (NEW.value IS DISTINCT FROM OLD.value OR NEW.comment IS DISTINCT FROM OLD.comment) THEN
        RAISE EXCEPTION 'a submitted setting proposal is frozen' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER setting_proposals_guard BEFORE UPDATE ON setting_proposals
    FOR EACH ROW EXECUTE FUNCTION guard_setting_proposal();

CREATE TRIGGER setting_proposals_no_delete BEFORE DELETE ON setting_proposals
    FOR EACH ROW EXECUTE FUNCTION reject_append_only_mutation();

CREATE TRIGGER setting_proposals_no_truncate BEFORE TRUNCATE ON setting_proposals
    FOR EACH STATEMENT EXECUTE FUNCTION reject_append_only_mutation();
