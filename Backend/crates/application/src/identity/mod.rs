//! Authentication of requests and the caller's own workspace (FR-01).

pub mod members;

use std::collections::BTreeSet;

use medina_domain::identity::{Access, BranchScope, Permission, PermissionScope};
use medina_domain::shared::ids::{BranchId, MembershipId, OrganizationId, UserId};
use serde::Serialize;
use time::OffsetDateTime;

use crate::context::{Actor, CommandMeta};
use crate::error::{AppError, AppResult};
use crate::ports::identity::{TokenError, TokenVerifier};
use crate::ports::store::{
    AccountRecord, Branch, IdentityStore, MembershipStatus, Organization, OrganizationStore,
    UserStatus,
};

/// The authenticated caller for one request, scoped to one organization.
#[derive(Debug, Clone)]
pub struct Principal {
    pub user_id: UserId,
    pub email: String,
    pub display_name: String,
    pub organization: Organization,
    pub membership_id: MembershipId,
    pub roles: Vec<String>,
    pub access: Access,
    pub issuer: String,
    pub session_id: Option<String>,
    pub token_expires_at: OffsetDateTime,
    /// As stored; re-validated against current access before use.
    stored_working_branch: Option<BranchId>,
}

impl Principal {
    pub fn organization_id(&self) -> OrganizationId {
        self.organization.id
    }

    pub fn actor(&self) -> Actor {
        Actor::User {
            user_id: self.user_id,
            session_id: self.session_id.clone(),
        }
    }

    pub fn require(&self, permission: Permission) -> AppResult<()> {
        Ok(self.access.require(permission)?)
    }

    pub fn require_at(&self, permission: Permission, branch: BranchId) -> AppResult<()> {
        Ok(self.access.require_at(permission, branch)?)
    }

    /// At one granted branch at least; see [`Access::require_somewhere`].
    pub fn require_somewhere(&self, permission: Permission) -> AppResult<()> {
        Ok(self.access.require_somewhere(permission)?)
    }

    /// A principal with the given access, for use-case unit tests.
    #[cfg(test)]
    pub(crate) fn for_tests(access: Access) -> Self {
        Self {
            user_id: UserId::new(),
            email: "tester@example.test".into(),
            display_name: "Tester".into(),
            organization: Organization {
                id: OrganizationId::new(),
                code: "TEST".into(),
                name: "Test".into(),
                active: true,
            },
            membership_id: MembershipId::new(),
            roles: Vec::new(),
            access,
            issuer: "https://idp.example.test".into(),
            session_id: None,
            token_expires_at: OffsetDateTime::UNIX_EPOCH,
            stored_working_branch: None,
        }
    }

    /// Command metadata for a write by this principal.
    pub fn command(
        &self,
        request_id: Option<String>,
        idempotency: Option<crate::context::IdempotencyKey>,
    ) -> CommandMeta {
        CommandMeta {
            organization_id: self.organization.id,
            actor: self.actor(),
            request_id,
            idempotency,
        }
    }
}

/// Verify a bearer token and build the principal for the selected organization.
///
/// `organization_hint` is required only when the user belongs to several organizations.
/// It is a selector, never trusted: the user must hold an active membership there.
pub async fn authenticate<V, S>(
    verifier: &V,
    store: &S,
    bearer: &str,
    organization_hint: Option<OrganizationId>,
) -> AppResult<Principal>
where
    V: TokenVerifier,
    S: IdentityStore,
{
    let token = verifier.verify(bearer).await.map_err(|e| match e {
        TokenError::Invalid(reason) => {
            tracing::info!(%reason, "rejected access token");
            AppError::Unauthenticated("invalid or expired access token".into())
        }
        TokenError::KeysUnavailable(reason) => {
            tracing::error!(%reason, "identity provider keys unavailable");
            AppError::Unauthenticated("identity provider unavailable; retry shortly".into())
        }
    })?;

    let account = store
        .resolve_account(&token)
        .await?
        .ok_or(AppError::NotProvisioned)?;

    check_account(&account, token.issued_at)?;

    let mut active = account
        .memberships
        .iter()
        .filter(|m| m.status == MembershipStatus::Active && m.organization.active);
    let membership = match organization_hint {
        Some(org) => active.find(|m| m.organization.id == org).ok_or_else(|| {
            AppError::Forbidden("no active membership in this organization".into())
        })?,
        None => {
            let first = active.next().ok_or(AppError::NotProvisioned)?;
            if active.next().is_some() {
                return Err(AppError::field(
                    "X-Organization-Id",
                    "member of several organizations; select one with the X-Organization-Id header",
                ));
            }
            first
        }
    };

    let permissions = membership.permission_codes.iter().filter_map(|code| {
        code.parse::<Permission>()
            .inspect_err(|_| tracing::error!(%code, "unknown permission code in database; ignored"))
            .ok()
    });
    let scope = if membership.all_branches {
        BranchScope::All
    } else {
        BranchScope::Only(membership.branch_ids.iter().copied().collect())
    };

    Ok(Principal {
        user_id: account.user_id,
        email: account.email,
        display_name: account.display_name,
        organization: membership.organization.clone(),
        membership_id: membership.membership_id,
        roles: membership.role_codes.clone(),
        access: Access::new(permissions, scope),
        issuer: token.issuer,
        session_id: token.session_id,
        token_expires_at: token.expires_at,
        stored_working_branch: membership.working_branch_id,
    })
}

/// Acts as a member of `organization` without a token, with the permissions of their roles
/// and their branches. For operator tools run on the server only: the development seed acts
/// as its synthetic users, so a maker and a checker stay two people. The API never calls
/// this; every request is still authenticated by [`authenticate`].
pub async fn act_as_member<S: IdentityStore>(
    store: &S,
    organization: &Organization,
    user: UserId,
) -> AppResult<Principal> {
    let member = store
        .get_member(organization.id, user)
        .await?
        .ok_or(AppError::NotFound("member"))?;
    if !organization.active
        || member.membership_status != MembershipStatus::Active
        || member.user_status == UserStatus::Disabled
    {
        return Err(AppError::Forbidden("the membership is not active".into()));
    }
    let roles = store.list_roles().await?;
    let permissions = roles
        .iter()
        .filter(|r| member.roles.contains(&r.code))
        .flat_map(|r| &r.permissions)
        .filter_map(|code| code.parse::<Permission>().ok());
    let scope = if member.all_branches {
        BranchScope::All
    } else {
        BranchScope::Only(member.branch_ids.iter().copied().collect())
    };
    let access = Access::new(permissions, scope);
    Ok(Principal {
        user_id: member.user_id,
        email: member.email,
        display_name: member.display_name,
        organization: organization.clone(),
        membership_id: member.membership_id,
        roles: member.roles,
        access,
        issuer: "operator".into(),
        session_id: None,
        token_expires_at: OffsetDateTime::now_utc(),
        stored_working_branch: None,
    })
}

fn check_account(account: &AccountRecord, issued_at: OffsetDateTime) -> AppResult<()> {
    match account.status {
        UserStatus::Active => {}
        UserStatus::Disabled => return Err(AppError::AccountDisabled),
        // resolve_account links invited users before returning them.
        UserStatus::Invited => return Err(AppError::NotProvisioned),
    }
    if account.session_revoked {
        return Err(AppError::Unauthenticated(
            "session has been signed out".into(),
        ));
    }
    // Token `iat` has one-second resolution: a token issued in the same second as the
    // revocation is rejected too (fail closed); the client simply signs in again.
    if let Some(cutoff) = account.sessions_revoked_before
        && issued_at.unix_timestamp() <= cutoff.unix_timestamp()
    {
        return Err(AppError::Unauthenticated("session has been revoked".into()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The caller's workspace
// ---------------------------------------------------------------------------

/// A branch the caller can access, with the branch-scoped permissions usable there.
#[derive(Debug, Clone, Serialize)]
pub struct BranchAccess {
    pub branch: Branch,
    pub permissions: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Workspace {
    pub user_id: UserId,
    pub email: String,
    pub display_name: String,
    pub organization: Organization,
    pub roles: Vec<String>,
    /// Organization-scoped permissions.
    pub organization_permissions: Vec<&'static str>,
    pub all_branches: bool,
    /// Active branches the caller can work in.
    pub branches: Vec<BranchAccess>,
    /// Selected working branch, if it is still active and accessible.
    pub working_branch_id: Option<BranchId>,
}

/// Active branches visible to the principal, each with its usable permissions.
pub async fn my_branches<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<BranchAccess>> {
    let branches = store.list_branches(principal.organization_id()).await?;
    Ok(branches
        .into_iter()
        .filter(|b| b.active && principal.access.can_access_branch(b.id))
        .map(|b| BranchAccess {
            permissions: principal
                .access
                .permissions_at(b.id)
                .iter()
                .map(|p| p.code())
                .collect(),
            branch: b,
        })
        .collect())
}

pub async fn workspace<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Workspace> {
    let branches = my_branches(store, principal).await?;
    let working_branch_id = principal
        .stored_working_branch
        .filter(|id| branches.iter().any(|b| b.branch.id == *id));
    let organization_permissions = principal
        .access
        .permissions()
        .iter()
        .filter(|p| p.scope() == PermissionScope::Organization)
        .map(|p| p.code())
        .collect();
    Ok(Workspace {
        user_id: principal.user_id,
        email: principal.email.clone(),
        display_name: principal.display_name.clone(),
        organization: principal.organization.clone(),
        roles: principal.roles.clone(),
        organization_permissions,
        all_branches: matches!(principal.access.branch_scope(), BranchScope::All),
        branches,
        working_branch_id,
    })
}

/// Select the working branch. The branch must exist in the caller's organization (else
/// 404), be active, and be within the caller's branch scope (else 403). Changing it never
/// changes ownership of existing documents.
pub async fn select_working_branch<O, I>(
    org_store: &O,
    identity_store: &I,
    principal: &Principal,
    branch_id: BranchId,
    request_id: Option<String>,
) -> AppResult<Workspace>
where
    O: OrganizationStore,
    I: IdentityStore,
{
    let branch = org_store
        .get_branch(principal.organization_id(), branch_id)
        .await?
        .ok_or(AppError::NotFound("branch"))?;
    if !principal.access.can_access_branch(branch.id) {
        return Err(AppError::Forbidden("no access to this branch".into()));
    }
    if !branch.active {
        return Err(AppError::InvalidState("branch is inactive".into()));
    }
    identity_store
        .set_working_branch(
            &principal.command(request_id, None),
            principal.membership_id,
            branch.id,
        )
        .await?;
    let mut principal = principal.clone();
    principal.stored_working_branch = Some(branch.id);
    workspace(org_store, &principal).await
}

/// Sign out the current identity-provider session in Medina: tokens carrying this `sid`
/// are rejected from now on. The client must also end the Keycloak session.
pub async fn sign_out<I: IdentityStore>(
    store: &I,
    principal: &Principal,
    request_id: Option<String>,
) -> AppResult<()> {
    let meta = principal.command(request_id, None);
    match &principal.session_id {
        Some(sid) => {
            store
                .revoke_session(&meta, principal.user_id, &principal.issuer, sid)
                .await
        }
        // No session ID in the token: fall back to revoking every session of this user.
        None => {
            store
                .revoke_user_sessions(&meta, principal.user_id, Some("sign-out without sid"))
                .await
        }
    }
}

/// Distinct, sorted list of role codes (input normalization for access changes).
pub(crate) fn normalize_roles(roles: &[String]) -> AppResult<Vec<String>> {
    let set: BTreeSet<String> = roles.iter().map(|r| r.trim().to_owned()).collect();
    if set.is_empty() {
        return Err(AppError::field("roles", "at least one role is required"));
    }
    Ok(set.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Duration;

    fn account(status: UserStatus) -> AccountRecord {
        AccountRecord {
            user_id: UserId::new(),
            email: "a@example.test".into(),
            display_name: "A".into(),
            status,
            sessions_revoked_before: None,
            session_revoked: false,
            memberships: vec![],
        }
    }

    #[test]
    fn disabled_account_is_rejected() {
        let now = OffsetDateTime::now_utc();
        assert_eq!(
            check_account(&account(UserStatus::Disabled), now),
            Err(AppError::AccountDisabled)
        );
    }

    #[test]
    fn token_issued_before_revocation_is_rejected() {
        let now = OffsetDateTime::now_utc();
        let mut a = account(UserStatus::Active);
        a.sessions_revoked_before = Some(now);
        assert!(check_account(&a, now - Duration::minutes(1)).is_err());
        assert!(check_account(&a, now).is_err(), "same second is rejected");
        assert!(check_account(&a, now + Duration::seconds(1)).is_ok());
    }

    #[test]
    fn signed_out_session_is_rejected() {
        let mut a = account(UserStatus::Active);
        a.session_revoked = true;
        assert!(check_account(&a, OffsetDateTime::now_utc()).is_err());
    }

    #[test]
    fn roles_are_deduplicated_and_required() {
        assert_eq!(
            normalize_roles(&["b".into(), " a ".into(), "b".into()]).unwrap(),
            vec!["a".to_owned(), "b".to_owned()]
        );
        assert!(normalize_roles(&[]).is_err());
    }
}
