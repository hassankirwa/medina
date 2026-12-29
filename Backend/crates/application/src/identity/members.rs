//! Administering who can use Medina, in what roles, and at which branches.

use medina_domain::identity::Permission;
use medina_domain::organization::display_name;
use medina_domain::shared::ids::{BranchId, UserId};

use super::{Principal, normalize_roles};
use crate::context::{CommandMeta, IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::ports::store::{
    IdentityStore, InviteMember, Member, MemberAccess, MembershipStatus, Role,
};

/// Unvalidated access input from a caller.
#[derive(Debug, Clone)]
pub struct AccessInput {
    pub roles: Vec<String>,
    pub all_branches: bool,
    pub branch_ids: Vec<BranchId>,
}

fn validate_access(input: &AccessInput) -> AppResult<MemberAccess> {
    let roles = normalize_roles(&input.roles)?;
    let mut branch_ids = input.branch_ids.clone();
    branch_ids.sort();
    branch_ids.dedup();
    if input.all_branches && !branch_ids.is_empty() {
        return Err(AppError::field(
            "branch_ids",
            "must be empty when all_branches is true",
        ));
    }
    Ok(MemberAccess {
        roles,
        all_branches: input.all_branches,
        branch_ids,
    })
}

fn validate_email(raw: &str) -> AppResult<String> {
    let email = raw.trim().to_owned();
    let valid = email.len() <= 320
        && !email.chars().any(char::is_whitespace)
        && matches!(email.split_once('@'), Some((local, domain)) if !local.is_empty() && domain.contains('.') && !domain.contains('@'));
    if valid {
        Ok(email)
    } else {
        Err(AppError::field("email", "must be a valid email address"))
    }
}

fn reason(raw: Option<&str>) -> AppResult<Option<&str>> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some(r) if r.chars().count() > 2000 => {
            Err(AppError::field("reason", "at most 2000 characters"))
        }
        Some(r) => Ok(Some(r)),
    }
}

/// Users may not change their own access or status: another administrator must do it.
/// This blocks self-escalation and accidental self-lockout.
fn not_self(principal: &Principal, user: UserId) -> AppResult<()> {
    if principal.user_id == user {
        Err(AppError::Forbidden(
            "you cannot change your own access; ask another administrator".into(),
        ))
    } else {
        Ok(())
    }
}

pub async fn list_roles<S: IdentityStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<Role>> {
    principal.require(Permission::UserRead)?;
    store.list_roles().await
}

pub async fn list_members<S: IdentityStore>(
    store: &S,
    principal: &Principal,
    page: Page,
) -> AppResult<Paged<Member>> {
    principal.require(Permission::UserRead)?;
    store.list_members(principal.organization_id(), page).await
}

pub async fn get_member<S: IdentityStore>(
    store: &S,
    principal: &Principal,
    user: UserId,
) -> AppResult<Member> {
    principal.require(Permission::UserRead)?;
    store
        .get_member(principal.organization_id(), user)
        .await?
        .ok_or(AppError::NotFound("user"))
}

/// A checked invitation, or everything that is wrong with it.
pub(crate) fn new_invitation(
    email: &str,
    name: &str,
    access: &AccessInput,
) -> Result<InviteMember, Vec<FieldError>> {
    let mut errors = Vec::new();
    let mut keep = |e: AppError| match e {
        AppError::Validation(found) => errors.extend(found),
        e => errors.push(FieldError {
            field: "email".into(),
            message: e.to_string(),
        }),
    };
    let email = validate_email(email).map_err(&mut keep).ok();
    let name = display_name("display_name", name)
        .map_err(|e| keep(e.into()))
        .ok();
    let access = validate_access(access).map_err(&mut keep).ok();
    match (email, name, access) {
        (Some(email), Some(display_name), Some(access)) => Ok(InviteMember {
            email,
            display_name,
            access,
        }),
        _ => Err(errors),
    }
}

/// Invite by email. The person signs in through Keycloak with that (verified) email, and
/// the first sign-in links their Keycloak account to this user.
pub async fn invite_member<S: IdentityStore>(
    store: &S,
    meta: &CommandMeta,
    email: &str,
    name: &str,
    access: &AccessInput,
) -> AppResult<Member> {
    let invite = new_invitation(email, name, access).map_err(AppError::Validation)?;
    store.invite_member(meta, &invite).await
}

pub async fn invite_member_as<S: IdentityStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    email: &str,
    name: &str,
    access: &AccessInput,
) -> AppResult<Member> {
    principal.require(Permission::UserManage)?;
    invite_member(
        store,
        &principal.command(request_id, Some(idempotency)),
        email,
        name,
        access,
    )
    .await
}

pub async fn set_member_access<S: IdentityStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    user: UserId,
    expected_version: i32,
    access: &AccessInput,
) -> AppResult<Member> {
    principal.require(Permission::UserManage)?;
    not_self(principal, user)?;
    let access = validate_access(access)?;
    store
        .set_member_access(
            &principal.command(request_id, None),
            user,
            expected_version,
            &access,
        )
        .await
}

#[allow(clippy::too_many_arguments)]
pub async fn set_membership_status<S: IdentityStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    user: UserId,
    expected_version: i32,
    status: MembershipStatus,
    reason_text: Option<&str>,
) -> AppResult<Member> {
    principal.require(Permission::UserManage)?;
    not_self(principal, user)?;
    let reason_text = reason(reason_text)?;
    store
        .set_membership_status(
            &principal.command(request_id, Some(idempotency)),
            user,
            expected_version,
            status,
            reason_text,
        )
        .await
}

pub async fn revoke_sessions<S: IdentityStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    user: UserId,
    reason_text: Option<&str>,
) -> AppResult<()> {
    principal.require(Permission::SessionRevoke)?;
    let reason_text = reason(reason_text)?;
    // The target must be a member of the caller's organization.
    store
        .get_member(principal.organization_id(), user)
        .await?
        .ok_or(AppError::NotFound("user"))?;
    store
        .revoke_user_sessions(
            &principal.command(request_id, Some(idempotency)),
            user,
            reason_text,
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_validation() {
        assert_eq!(validate_email(" a@b.test ").unwrap(), "a@b.test");
        for bad in ["", "a", "a@b", "@b.test", "a b@c.test", "a@b@c.test"] {
            assert!(validate_email(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn all_branches_excludes_explicit_grants() {
        let input = AccessInput {
            roles: vec!["auditor".into()],
            all_branches: true,
            branch_ids: vec![BranchId::new()],
        };
        assert!(validate_access(&input).is_err());
    }

    #[test]
    fn branch_ids_are_deduplicated() {
        let b = BranchId::new();
        let input = AccessInput {
            roles: vec!["auditor".into()],
            all_branches: false,
            branch_ids: vec![b, b],
        };
        assert_eq!(validate_access(&input).unwrap().branch_ids, vec![b]);
    }
}
