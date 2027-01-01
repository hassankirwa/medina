-- Invitation and password-reset emails. Medina asks Keycloak to email a person a link to choose
-- their own password; no password passes through Medina. One row per email asked for; the
-- worker sends it and records how it ended, once. Nothing about the link itself is kept.

CREATE TABLE login_emails (
    id              uuid        PRIMARY KEY,
    organization_id uuid        NOT NULL REFERENCES organizations (id),
    user_id         uuid        NOT NULL,
    purpose         text        NOT NULL CHECK (purpose IN ('invitation', 'password_reset')),
    status          text        NOT NULL DEFAULT 'pending'
                                CHECK (status IN ('pending', 'sent', 'failed')),
    -- Why it failed, in words an administrator can act on.
    error           text        CHECK (error IS NULL OR char_length(error) BETWEEN 1 AND 500),
    requested_by    uuid        REFERENCES users (id),
    requested_at    timestamptz NOT NULL DEFAULT now(),
    finished_at     timestamptz,
    FOREIGN KEY (organization_id, user_id) REFERENCES memberships (organization_id, user_id),
    CONSTRAINT login_emails_outcome CHECK (
        (status = 'pending' AND finished_at IS NULL AND error IS NULL)
        OR (status = 'sent' AND finished_at IS NOT NULL AND error IS NULL)
        OR (status = 'failed' AND finished_at IS NOT NULL AND error IS NOT NULL))
);

CREATE INDEX login_emails_by_member
    ON login_emails (organization_id, user_id, requested_at DESC, id DESC);

-- At most one on its way to a person.
CREATE UNIQUE INDEX login_emails_one_pending
    ON login_emails (organization_id, user_id) WHERE status = 'pending';
