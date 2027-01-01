//! Users, memberships, roles, branch grants and session revocation.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::identity::VerifiedToken;
use medina_application::ports::login_emails::{LoginEmail, LoginEmailPurpose};
use medina_application::ports::store::{
    AccountRecord, IdentityStore, InviteMember, Member, MemberAccess, MembershipRecord,
    MembershipStatus, Organization, Role, UserStatus,
};
use medina_application::{AppError, AppResult};
use medina_domain::shared::ids::{BranchId, LoginEmailId, MembershipId, OrganizationId, UserId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::login_emails::queue_login_email;
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit, audit_meta, check_version, claim, complete,
    constraint, db,
};

/// How long a signed-out session ID stays on the deny list. Longer than any realistic
/// Keycloak SSO session, so refreshed tokens for that session stay rejected.
macro_rules! revoked_session_retention {
    () => {
        "30 days"
    };
}

fn user_status(raw: &str) -> AppResult<UserStatus> {
    match raw {
        "invited" => Ok(UserStatus::Invited),
        "active" => Ok(UserStatus::Active),
        "disabled" => Ok(UserStatus::Disabled),
        other => Err(AppError::internal(format!("unknown user_status {other}"))),
    }
}

pub(super) fn membership_status(raw: &str) -> AppResult<MembershipStatus> {
    match raw {
        "active" => Ok(MembershipStatus::Active),
        "suspended" => Ok(MembershipStatus::Suspended),
        other => Err(AppError::internal(format!(
            "unknown membership_status {other}"
        ))),
    }
}

fn status_text(s: MembershipStatus) -> &'static str {
    match s {
        MembershipStatus::Active => "active",
        MembershipStatus::Suspended => "suspended",
    }
}

fn branch_ids(raw: Vec<Uuid>) -> Vec<BranchId> {
    raw.into_iter().map(BranchId::from_uuid).collect()
}

macro_rules! member_select {
    () => {
        "
    SELECT u.id AS user_id, m.id AS membership_id, u.email, u.display_name,
           u.status::text AS user_status, m.status::text AS membership_status,
           u.idp_subject IS NOT NULL AS linked, m.all_branches, m.version, m.created_at,
           COALESCE((SELECT array_agg(r.role_code ORDER BY r.role_code)
                     FROM membership_roles r WHERE r.membership_id = m.id), '{}') AS roles,
           COALESCE((SELECT array_agg(g.branch_id ORDER BY g.branch_id)
                     FROM branch_grants g WHERE g.membership_id = m.id), '{}') AS branch_ids,
           le.id AS login_email_id, le.purpose AS login_email_purpose,
           le.status AS login_email_status, le.error AS login_email_error,
           le.requested_at AS login_email_requested_at, le.finished_at AS login_email_finished_at
    FROM memberships m JOIN users u ON u.id = m.user_id
    LEFT JOIN LATERAL (
        SELECT * FROM login_emails e
        WHERE e.organization_id = m.organization_id AND e.user_id = m.user_id
        ORDER BY e.requested_at DESC, e.id DESC LIMIT 1) le ON true"
    };
}

fn login_email_row(row: &PgRow) -> AppResult<Option<LoginEmail>> {
    let Some(id) = row
        .try_get::<Option<Uuid>, _>("login_email_id")
        .map_err(db)?
    else {
        return Ok(None);
    };
    let purpose: String = row.try_get("login_email_purpose").map_err(db)?;
    let status: String = row.try_get("login_email_status").map_err(db)?;
    Ok(Some(LoginEmail {
        id: LoginEmailId::from_uuid(id),
        purpose: purpose.parse().map_err(AppError::internal)?,
        status: status.parse().map_err(AppError::internal)?,
        error: row.try_get("login_email_error").map_err(db)?,
        requested_at: row.try_get("login_email_requested_at").map_err(db)?,
        finished_at: row.try_get("login_email_finished_at").map_err(db)?,
    }))
}

fn member_row(row: &PgRow) -> AppResult<Member> {
    Ok(Member {
        user_id: UserId::from_uuid(row.try_get("user_id").map_err(db)?),
        membership_id: MembershipId::from_uuid(row.try_get("membership_id").map_err(db)?),
        email: row.try_get("email").map_err(db)?,
        display_name: row.try_get("display_name").map_err(db)?,
        user_status: user_status(row.try_get("user_status").map_err(db)?)?,
        membership_status: membership_status(row.try_get("membership_status").map_err(db)?)?,
        linked: row.try_get("linked").map_err(db)?,
        roles: row.try_get("roles").map_err(db)?,
        all_branches: row.try_get("all_branches").map_err(db)?,
        branch_ids: branch_ids(row.try_get("branch_ids").map_err(db)?),
        version: row.try_get("version").map_err(db)?,
        created_at: row.try_get("created_at").map_err(db)?,
        login_email: login_email_row(row)?,
    })
}

pub(super) async fn load_member(
    conn: &mut PgConnection,
    org: OrganizationId,
    user: UserId,
) -> AppResult<Option<Member>> {
    let row = sqlx::query(concat!(
        member_select!(),
        " WHERE m.organization_id = $1 AND m.user_id = $2"
    ))
    .bind(org.as_uuid())
    .bind(user.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)?;
    row.as_ref().map(member_row).transpose()
}

/// Serialize access changes within one organization so the last-manager check below
/// cannot be raced by two administrators demoting each other concurrently.
async fn lock_org_access(conn: &mut PgConnection, org: OrganizationId) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('medina.access:' || $1::text, 0))")
        .bind(org.as_uuid())
        .execute(conn)
        .await
        .map_err(db)?;
    Ok(())
}

/// Refuse a change that leaves no active, linked member able to manage users.
async fn ensure_user_manager_remains(
    conn: &mut PgConnection,
    org: OrganizationId,
) -> AppResult<()> {
    let managers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM memberships m JOIN users u ON u.id = m.user_id
         WHERE m.organization_id = $1 AND m.status = 'active' AND u.status = 'active'
           AND EXISTS (SELECT 1 FROM membership_roles r
                       JOIN role_permissions rp ON rp.role_code = r.role_code
                       WHERE r.membership_id = m.id AND rp.permission_code = 'identity.user.manage')",
    )
    .bind(org.as_uuid())
    .fetch_one(conn)
    .await
    .map_err(db)?;
    if managers == 0 {
        Err(AppError::InvalidState(
            "this change would leave the organization without an active user administrator".into(),
        ))
    } else {
        Ok(())
    }
}

/// Validate role codes and branch IDs (branches must belong to `org`).
async fn validate_access(
    conn: &mut PgConnection,
    org: OrganizationId,
    access: &MemberAccess,
) -> AppResult<()> {
    let known: Vec<String> = sqlx::query_scalar("SELECT code FROM roles WHERE code = ANY($1)")
        .bind(&access.roles)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
    let unknown: Vec<&str> = access
        .roles
        .iter()
        .filter(|r| !known.contains(r))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        return Err(AppError::field(
            "roles",
            format!("unknown role(s): {}", unknown.join(", ")),
        ));
    }
    let ids: Vec<Uuid> = access.branch_ids.iter().map(|b| b.as_uuid()).collect();
    let found: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM branches WHERE organization_id = $1 AND id = ANY($2)",
    )
    .bind(org.as_uuid())
    .bind(&ids)
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    if usize::try_from(found).ok() != Some(ids.len()) {
        return Err(AppError::field(
            "branch_ids",
            "one or more branches do not exist",
        ));
    }
    Ok(())
}

async fn write_access(
    conn: &mut PgConnection,
    org: OrganizationId,
    membership: MembershipId,
    access: &MemberAccess,
) -> AppResult<()> {
    sqlx::query("DELETE FROM membership_roles WHERE membership_id = $1")
        .bind(membership.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    sqlx::query("DELETE FROM branch_grants WHERE membership_id = $1")
        .bind(membership.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    sqlx::query(
        "INSERT INTO membership_roles (organization_id, membership_id, role_code)
         SELECT $1, $2, unnest($3::text[])",
    )
    .bind(org.as_uuid())
    .bind(membership.as_uuid())
    .bind(&access.roles)
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    let ids: Vec<Uuid> = access.branch_ids.iter().map(|b| b.as_uuid()).collect();
    sqlx::query(
        "INSERT INTO branch_grants (organization_id, membership_id, branch_id)
         SELECT $1, $2, unnest($3::uuid[])",
    )
    .bind(org.as_uuid())
    .bind(membership.as_uuid())
    .bind(&ids)
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    Ok(())
}

fn access_audit(roles: &[String], all_branches: bool, branches: &[BranchId]) -> serde_json::Value {
    json!({"roles": roles, "all_branches": all_branches, "branch_ids": branches})
}

/// Lock the membership row and check its version.
async fn lock_membership(
    conn: &mut PgConnection,
    org: OrganizationId,
    user: UserId,
    expected_version: i32,
) -> AppResult<Member> {
    let version: Option<i32> = sqlx::query_scalar(
        "SELECT version FROM memberships WHERE organization_id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(user.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    check_version(version.ok_or(AppError::NotFound("user"))?, expected_version)?;
    load_member(conn, org, user)
        .await?
        .ok_or(AppError::NotFound("user"))
}

impl PgDirectory {
    /// Link an invited user to an identity-provider account by verified email. Returns
    /// whether a user was linked. A concurrent link of the same subject is harmless.
    async fn link_invitation(&self, token: &VerifiedToken, email: &str) -> AppResult<bool> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let linked: Option<Uuid> = sqlx::query_scalar(
            "UPDATE users SET idp_issuer = $1, idp_subject = $2, linked_at = now(), status = 'active',
                    version = version + 1, updated_at = now()
             WHERE lower(email) = lower($3) AND status = 'invited'
             RETURNING id",
        )
        .bind(&token.issuer)
        .bind(&token.subject)
        .bind(email)
        .fetch_optional(&mut *tx)
        .await
        .or_else(|e| match constraint(&e) {
            // Another request linked this subject first.
            Some((c, _)) if c == UNIQUE_VIOLATION => Ok(None),
            _ => Err(db(e)),
        })?;
        let Some(user_id) = linked else {
            return Ok(false);
        };
        let orgs: Vec<Uuid> =
            sqlx::query_scalar("SELECT organization_id FROM memberships WHERE user_id = $1")
                .bind(user_id)
                .fetch_all(&mut *tx)
                .await
                .map_err(db)?;
        let actor = medina_application::context::Actor::User {
            user_id: UserId::from_uuid(user_id),
            session_id: token.session_id.clone(),
        };
        for org in orgs {
            audit(
                &mut tx,
                OrganizationId::from_uuid(org),
                &actor,
                None,
                AuditEntry {
                    action: "identity.user.linked",
                    object_type: "user",
                    object_id: Some(user_id),
                    reason: None,
                    changes: json!({"idp_issuer": token.issuer, "idp_subject": token.subject}),
                },
            )
            .await?;
        }
        tx.commit().await.map_err(db)?;
        tracing::info!(%user_id, "linked invited user to identity provider account");
        Ok(true)
    }

    async fn find_account(&self, token: &VerifiedToken) -> AppResult<Option<AccountRecord>> {
        let Some(user) = sqlx::query(
            "SELECT id, email, display_name, status::text AS status, sessions_revoked_before,
                    EXISTS (SELECT 1 FROM revoked_sessions s
                            WHERE s.idp_issuer = $1 AND s.session_id = $3) AS session_revoked
             FROM users WHERE idp_issuer = $1 AND idp_subject = $2",
        )
        .bind(&token.issuer)
        .bind(&token.subject)
        .bind(token.session_id.as_deref())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        else {
            return Ok(None);
        };
        let user_id: Uuid = user.try_get("id").map_err(db)?;

        let rows = sqlx::query(
            "SELECT m.id, m.status::text AS status, m.all_branches, m.working_branch_id,
                    o.id AS org_id, o.code AS org_code, o.name AS org_name, o.active AS org_active,
                    COALESCE((SELECT array_agg(g.branch_id ORDER BY g.branch_id)
                              FROM branch_grants g WHERE g.membership_id = m.id), '{}') AS branch_ids,
                    COALESCE((SELECT array_agg(r.role_code ORDER BY r.role_code)
                              FROM membership_roles r WHERE r.membership_id = m.id), '{}') AS roles,
                    COALESCE((SELECT array_agg(DISTINCT rp.permission_code)
                              FROM membership_roles r
                              JOIN role_permissions rp ON rp.role_code = r.role_code
                              WHERE r.membership_id = m.id), '{}') AS permissions
             FROM memberships m JOIN organizations o ON o.id = m.organization_id
             WHERE m.user_id = $1 ORDER BY o.code",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;

        let memberships = rows
            .iter()
            .map(|r| {
                let working: Option<Uuid> = r.try_get("working_branch_id").map_err(db)?;
                Ok(MembershipRecord {
                    membership_id: MembershipId::from_uuid(r.try_get("id").map_err(db)?),
                    organization: Organization {
                        id: OrganizationId::from_uuid(r.try_get("org_id").map_err(db)?),
                        code: r.try_get("org_code").map_err(db)?,
                        name: r.try_get("org_name").map_err(db)?,
                        active: r.try_get("org_active").map_err(db)?,
                    },
                    status: membership_status(r.try_get("status").map_err(db)?)?,
                    all_branches: r.try_get("all_branches").map_err(db)?,
                    branch_ids: branch_ids(r.try_get("branch_ids").map_err(db)?),
                    role_codes: r.try_get("roles").map_err(db)?,
                    permission_codes: r.try_get("permissions").map_err(db)?,
                    working_branch_id: working.map(BranchId::from_uuid),
                })
            })
            .collect::<AppResult<Vec<_>>>()?;

        Ok(Some(AccountRecord {
            user_id: UserId::from_uuid(user_id),
            email: user.try_get("email").map_err(db)?,
            display_name: user.try_get("display_name").map_err(db)?,
            status: user_status(user.try_get("status").map_err(db)?)?,
            sessions_revoked_before: user.try_get("sessions_revoked_before").map_err(db)?,
            session_revoked: user.try_get("session_revoked").map_err(db)?,
            memberships,
        }))
    }
}

/// Creates the user if the email is new, then the membership with its roles and branches, and
/// the audit event, inside the caller's transaction. `import_run` is the list import it came
/// from, if one. With `login_email`, someone who has not signed in yet is also emailed a link
/// to choose a password.
pub(super) async fn insert_invitation(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    invite: &InviteMember,
    import_run: Option<Uuid>,
    login_email: bool,
) -> AppResult<UserId> {
    let org = meta.organization_id;
    validate_access(&mut *conn, org, &invite.access).await?;

    sqlx::query(
        "INSERT INTO users (id, email, display_name, status) VALUES ($1, $2, $3, 'invited')
         ON CONFLICT ((lower(email))) DO NOTHING",
    )
    .bind(UserId::new().as_uuid())
    .bind(&invite.email)
    .bind(&invite.display_name)
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    let (user_id, signs_in_first): (Uuid, bool) =
        sqlx::query_as("SELECT id, status = 'invited' FROM users WHERE lower(email) = lower($1)")
            .bind(&invite.email)
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;

    let membership = MembershipId::new();
    sqlx::query(
        "INSERT INTO memberships (id, organization_id, user_id, all_branches) VALUES ($1, $2, $3, $4)",
    )
    .bind(membership.as_uuid())
    .bind(org.as_uuid())
    .bind(user_id)
    .bind(invite.access.all_branches)
    .execute(&mut *conn)
    .await
    .map_err(|e| match constraint(&e) {
        Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
            code: "ALREADY_MEMBER",
            message: format!("{} is already a member of this organization", invite.email),
        },
        _ => db(e),
    })?;
    write_access(&mut *conn, org, membership, &invite.access).await?;

    let mut changes = json!({"after": {
        "email": invite.email,
        "display_name": invite.display_name,
        "access": access_audit(&invite.access.roles, invite.access.all_branches, &invite.access.branch_ids),
    }});
    if let Some(run) = import_run {
        changes["import_run_id"] = json!(run);
    }
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "identity.member.invited",
            object_type: "user",
            object_id: Some(user_id),
            reason: None,
            changes,
        },
    )
    .await?;
    let user = UserId::from_uuid(user_id);
    if login_email && signs_in_first {
        queue_login_email(&mut *conn, meta, user, LoginEmailPurpose::Invitation).await?;
    }
    Ok(user)
}

impl IdentityStore for PgDirectory {
    async fn resolve_account(&self, token: &VerifiedToken) -> AppResult<Option<AccountRecord>> {
        if let Some(account) = self.find_account(token).await? {
            return Ok(Some(account));
        }
        // Only a verified email can claim an invitation, and only once.
        match (&token.email, token.email_verified) {
            (Some(email), true) => {
                self.link_invitation(token, email).await?;
                self.find_account(token).await
            }
            _ => Ok(None),
        }
    }

    async fn set_working_branch(
        &self,
        meta: &CommandMeta,
        membership: MembershipId,
        branch: BranchId,
    ) -> AppResult<()> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let previous: Option<Option<Uuid>> = sqlx::query_scalar(
            "UPDATE memberships m SET working_branch_id = $3, updated_at = now()
             FROM memberships old
             WHERE m.id = old.id AND m.organization_id = $1 AND m.id = $2
             RETURNING old.working_branch_id",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(membership.as_uuid())
        .bind(branch.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let previous = previous.ok_or(AppError::NotFound("membership"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "identity.working_branch.selected",
                object_type: "membership",
                object_id: Some(membership.as_uuid()),
                reason: None,
                changes: json!({"before": previous, "after": branch}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)
    }

    async fn revoke_session(
        &self,
        meta: &CommandMeta,
        user: UserId,
        issuer: &str,
        session_id: &str,
    ) -> AppResult<()> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query(concat!(
            "INSERT INTO revoked_sessions (idp_issuer, session_id, user_id, expires_at)
             VALUES ($1, $2, $3, now() + interval '",
            revoked_session_retention!(),
            "')
             ON CONFLICT DO NOTHING"
        ))
        .bind(issuer)
        .bind(session_id)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "identity.session.signed_out",
                object_type: "user",
                object_id: Some(user.as_uuid()),
                reason: None,
                changes: json!({}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)
    }

    async fn list_roles(&self) -> AppResult<Vec<Role>> {
        let rows = sqlx::query(
            "SELECT r.code, r.name, r.description,
                    COALESCE(array_agg(rp.permission_code ORDER BY rp.permission_code)
                             FILTER (WHERE rp.permission_code IS NOT NULL), '{}') AS permissions
             FROM roles r LEFT JOIN role_permissions rp ON rp.role_code = r.code
             GROUP BY r.code ORDER BY r.code",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(Role {
                    code: r.try_get("code").map_err(db)?,
                    name: r.try_get("name").map_err(db)?,
                    description: r.try_get("description").map_err(db)?,
                    permissions: r.try_get("permissions").map_err(db)?,
                })
            })
            .collect()
    }

    async fn list_members(&self, org: OrganizationId, page: Page) -> AppResult<Paged<Member>> {
        let rows = sqlx::query(concat!(
            member_select!(),
            " WHERE m.organization_id = $1 AND ($2::uuid IS NULL OR m.id > $2)
             ORDER BY m.id LIMIT $3"
        ))
        .bind(org.as_uuid())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows.iter().map(member_row).collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        let next_cursor = if more {
            items.last().map(|m| m.membership_id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn get_member(&self, org: OrganizationId, user: UserId) -> AppResult<Option<Member>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_member(&mut conn, org, user).await
    }

    async fn invite_member(&self, meta: &CommandMeta, invite: &InviteMember) -> AppResult<Member> {
        const SCOPE: &str = "users.invite";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(member) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(member);
        }
        let user_id = insert_invitation(&mut tx, meta, invite, None, self.login_emails).await?;
        let member = load_member(&mut tx, org, user_id)
            .await?
            .ok_or_else(|| AppError::internal("invited member not found"))?;
        complete(&mut tx, meta, SCOPE, &member).await?;
        tx.commit().await.map_err(db)?;
        Ok(member)
    }

    async fn set_member_access(
        &self,
        meta: &CommandMeta,
        user: UserId,
        expected_version: i32,
        access: &MemberAccess,
    ) -> AppResult<Member> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        lock_org_access(&mut tx, org).await?;
        let before = lock_membership(&mut tx, org, user, expected_version).await?;
        validate_access(&mut tx, org, access).await?;
        write_access(&mut tx, org, before.membership_id, access).await?;
        sqlx::query(
            "UPDATE memberships SET all_branches = $2, version = version + 1, updated_at = now() WHERE id = $1",
        )
        .bind(before.membership_id.as_uuid())
        .bind(access.all_branches)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        ensure_user_manager_remains(&mut tx, org).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "identity.member.access_changed",
                object_type: "user",
                object_id: Some(user.as_uuid()),
                reason: None,
                changes: json!({
                    "before": access_audit(&before.roles, before.all_branches, &before.branch_ids),
                    "after": access_audit(&access.roles, access.all_branches, &access.branch_ids),
                }),
            },
        )
        .await?;
        let member = load_member(&mut tx, org, user)
            .await?
            .ok_or_else(|| AppError::internal("member vanished"))?;
        tx.commit().await.map_err(db)?;
        Ok(member)
    }

    async fn set_membership_status(
        &self,
        meta: &CommandMeta,
        user: UserId,
        expected_version: i32,
        status: MembershipStatus,
        reason: Option<&str>,
    ) -> AppResult<Member> {
        let scope = match status {
            MembershipStatus::Suspended => "users.suspend",
            MembershipStatus::Active => "users.reactivate",
        };
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(member) = claim(&mut tx, meta, scope).await? {
            return Ok(member);
        }
        lock_org_access(&mut tx, org).await?;
        let before = lock_membership(&mut tx, org, user, expected_version).await?;
        if before.membership_status == status {
            return Err(AppError::InvalidState(format!(
                "membership is already {}",
                status_text(status)
            )));
        }
        sqlx::query(
            "UPDATE memberships SET status = $2::membership_status, version = version + 1, updated_at = now()
             WHERE id = $1",
        )
        .bind(before.membership_id.as_uuid())
        .bind(status_text(status))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        ensure_user_manager_remains(&mut tx, org).await?;
        let action = match status {
            MembershipStatus::Suspended => "identity.member.suspended",
            MembershipStatus::Active => "identity.member.reactivated",
        };
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action,
                object_type: "user",
                object_id: Some(user.as_uuid()),
                reason,
                changes: json!({"before": status_text(before.membership_status), "after": status_text(status)}),
            },
        )
        .await?;
        let member = load_member(&mut tx, org, user)
            .await?
            .ok_or_else(|| AppError::internal("member vanished"))?;
        complete(&mut tx, meta, scope, &member).await?;
        tx.commit().await.map_err(db)?;
        Ok(member)
    }

    async fn revoke_user_sessions(
        &self,
        meta: &CommandMeta,
        user: UserId,
        reason: Option<&str>,
    ) -> AppResult<()> {
        const SCOPE: &str = "users.revoke_sessions";
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(()) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(());
        }
        let updated = sqlx::query(
            "UPDATE users SET sessions_revoked_before = now(), updated_at = now()
             WHERE id = $1 AND EXISTS (SELECT 1 FROM memberships WHERE user_id = $1 AND organization_id = $2)",
        )
        .bind(user.as_uuid())
        .bind(meta.organization_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
        if updated == 0 {
            return Err(AppError::NotFound("user"));
        }
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "identity.sessions.revoked",
                object_type: "user",
                object_id: Some(user.as_uuid()),
                reason,
                changes: json!({}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &()).await?;
        tx.commit().await.map_err(db)
    }
}
