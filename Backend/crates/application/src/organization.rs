//! Branches and stock locations.

use medina_domain::identity::Permission;
use medina_domain::organization::{BranchKind, Code, LocationCode, LocationType, display_name};
use medina_domain::shared::ids::{BranchId, LocationId};

use crate::context::{CommandMeta, IdempotencyKey};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::store::{
    Branch, BranchChanges, Location, NewBranch, NewLocation, OrganizationStore,
};

pub const DEFAULT_TIMEZONE: &str = "Africa/Nairobi";

/// Branch managers see every branch; everyone else sees only branches in their scope.
fn can_see(principal: &Principal, branch: BranchId) -> bool {
    principal.access.has(Permission::BranchManage) || principal.access.can_access_branch(branch)
}

fn timezone(raw: Option<&str>) -> AppResult<String> {
    let tz = raw.map(str::trim).unwrap_or(DEFAULT_TIMEZONE);
    // Existence is checked against pg_timezone_names by the store.
    if tz.is_empty()
        || tz.len() > 64
        || !tz
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/_-+".contains(c))
    {
        return Err(AppError::field(
            "timezone",
            "must be an IANA time zone such as Africa/Nairobi",
        ));
    }
    Ok(tz.to_owned())
}

pub async fn list_branches<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<Branch>> {
    let all = store.list_branches(principal.organization_id()).await?;
    Ok(all
        .into_iter()
        .filter(|b| can_see(principal, b.id))
        .collect())
}

/// Branches outside the caller's scope are reported as not found.
pub async fn get_branch<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    id: BranchId,
) -> AppResult<Branch> {
    match store.get_branch(principal.organization_id(), id).await? {
        Some(b) if can_see(principal, b.id) => Ok(b),
        _ => Err(AppError::NotFound("branch")),
    }
}

pub async fn create_branch<S: OrganizationStore>(
    store: &S,
    meta: &CommandMeta,
    code: &str,
    name: &str,
    kind: BranchKind,
    tz: Option<&str>,
) -> AppResult<Branch> {
    let new = NewBranch {
        code: Code::parse("code", code)?,
        name: display_name("name", name)?,
        kind,
        timezone: timezone(tz)?,
    };
    store.create_branch(meta, &new).await
}

#[allow(clippy::too_many_arguments)]
pub async fn create_branch_as<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    code: &str,
    name: &str,
    kind: BranchKind,
    tz: Option<&str>,
) -> AppResult<Branch> {
    principal.require(Permission::BranchManage)?;
    create_branch(
        store,
        &principal.command(request_id, Some(idempotency)),
        code,
        name,
        kind,
        tz,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn update_branch<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: BranchId,
    expected_version: i32,
    name: Option<&str>,
    tz: Option<&str>,
    active: Option<bool>,
) -> AppResult<Branch> {
    principal.require(Permission::BranchManage)?;
    let changes = BranchChanges {
        name: name.map(|n| display_name("name", n)).transpose()?,
        timezone: tz.map(|t| timezone(Some(t))).transpose()?,
        active,
    };
    if changes.name.is_none() && changes.timezone.is_none() && changes.active.is_none() {
        return Err(AppError::field("body", "no changes supplied"));
    }
    store
        .update_branch(
            &principal.command(request_id, None),
            id,
            expected_version,
            &changes,
        )
        .await
}

pub async fn list_locations<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    branch: BranchId,
) -> AppResult<Vec<Location>> {
    let branch = get_branch(store, principal, branch).await?;
    store
        .list_locations(principal.organization_id(), branch.id)
        .await
}

pub async fn create_location<S: OrganizationStore>(
    store: &S,
    meta: &CommandMeta,
    branch_id: BranchId,
    parent: Option<LocationId>,
    code: &str,
    name: &str,
    location_type: LocationType,
) -> AppResult<Location> {
    let new = NewLocation {
        branch_id,
        parent_location_id: parent,
        code: LocationCode::parse(code)?,
        name: display_name("name", name)?,
        location_type,
    };
    store.create_location(meta, &new).await
}

#[allow(clippy::too_many_arguments)]
pub async fn create_location_as<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    branch_id: BranchId,
    parent: Option<LocationId>,
    code: &str,
    name: &str,
    location_type: LocationType,
) -> AppResult<Location> {
    principal.require(Permission::BranchManage)?;
    get_branch(store, principal, branch_id).await?;
    create_location(
        store,
        &principal.command(request_id, Some(idempotency)),
        branch_id,
        parent,
        code,
        name,
        location_type,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timezone_defaults_and_validates() {
        assert_eq!(timezone(None).unwrap(), "Africa/Nairobi");
        assert_eq!(timezone(Some("Etc/GMT+3")).unwrap(), "Etc/GMT+3");
        assert!(timezone(Some("")).is_err());
        assert!(timezone(Some("Africa/Nairobi; DROP")).is_err());
    }
}
