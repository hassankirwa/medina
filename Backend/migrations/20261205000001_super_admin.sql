-- Super administrator (BD-40, product owner, 2026-12-05).
--
-- One role that holds every permission. It is an ordinary role, not a bypass: every
-- check still runs through role permissions and branch grants, so a super admin also
-- needs "all branches" (or the branches they work at) to act at a branch, and every
-- action is audited under their own name. The record-level four-eyes rule (ADR 0009:
-- no approving what you drafted, edited, submitted or posted) still applies, so a super
-- admin never approves their own work; the role-level split in the matrix
-- (access_model.md) is waived for this role only.

INSERT INTO roles (code, name, description) VALUES
    ('super_admin', 'Super administrator',
     'Every permission in the system. Still audited, and still cannot approve their own work.');

INSERT INTO role_permissions (role_code, permission_code)
SELECT 'super_admin', code FROM permissions;

-- Permissions added by later migrations reach the super admin without anyone
-- remembering to grant them.
CREATE FUNCTION grant_new_permission_to_super_admin() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO role_permissions (role_code, permission_code)
    VALUES ('super_admin', NEW.code)
    ON CONFLICT DO NOTHING;
    RETURN NEW;
END;
$$;

CREATE TRIGGER permissions_grant_super_admin
    AFTER INSERT ON permissions
    FOR EACH ROW EXECUTE FUNCTION grant_new_permission_to_super_admin();
