//! Persistence contracts for organization structure, identity and audit.
//!
//! Each command method is one atomic business transaction: the state change, its audit
//! event and its idempotency record commit together or not at all. Authorization is
//! decided by the application before calling a command; stores still scope every query
//! by organization so a foreign ID can never match.

use medina_domain::organization::{BranchKind, Code, LocationCode, LocationType};
use medina_domain::shared::ids::{BranchId, LocationId, MembershipId, OrganizationId, UserId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::{Actor, CommandMeta, Page, Paged};
use crate::error::AppResult;
use crate::ports::identity::VerifiedToken;
use crate::ports::login_emails::LoginEmail;

// ---------------------------------------------------------------------------
// Organization structure
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Organization {
    pub id: OrganizationId,
    pub code: String,
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub id: BranchId,
    pub code: String,
    pub name: String,
    pub kind: BranchKind,
    pub timezone: String,
    pub active: bool,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub id: LocationId,
    pub branch_id: BranchId,
    pub parent_location_id: Option<LocationId>,
    pub code: String,
    pub name: String,
    pub location_type: LocationType,
    pub active: bool,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub struct NewBranch {
    pub code: Code,
    pub name: String,
    pub kind: BranchKind,
    pub timezone: String,
}

#[derive(Debug, Clone, Default)]
pub struct BranchChanges {
    pub name: Option<String>,
    pub timezone: Option<String>,
    pub active: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct NewLocation {
    pub branch_id: BranchId,
    pub parent_location_id: Option<LocationId>,
    pub code: LocationCode,
    pub name: String,
    pub location_type: LocationType,
}

pub trait OrganizationStore: Send + Sync {
    /// Operator bootstrap (CLI). Fails with `Duplicate` if the code exists.
    fn create_organization(
        &self,
        code: &Code,
        name: &str,
        actor: &Actor,
    ) -> impl Future<Output = AppResult<Organization>> + Send;

    fn find_organization(
        &self,
        code: &str,
    ) -> impl Future<Output = AppResult<Option<Organization>>> + Send;

    fn list_branches(
        &self,
        org: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<Branch>>> + Send;

    fn get_branch(
        &self,
        org: OrganizationId,
        id: BranchId,
    ) -> impl Future<Output = AppResult<Option<Branch>>> + Send;

    fn create_branch(
        &self,
        meta: &CommandMeta,
        new: &NewBranch,
    ) -> impl Future<Output = AppResult<Branch>> + Send;

    /// Fails with `VersionConflict` unless the branch is at `expected_version`.
    fn update_branch(
        &self,
        meta: &CommandMeta,
        id: BranchId,
        expected_version: i32,
        changes: &BranchChanges,
    ) -> impl Future<Output = AppResult<Branch>> + Send;

    fn list_locations(
        &self,
        org: OrganizationId,
        branch: BranchId,
    ) -> impl Future<Output = AppResult<Vec<Location>>> + Send;

    fn create_location(
        &self,
        meta: &CommandMeta,
        new: &NewLocation,
    ) -> impl Future<Output = AppResult<Location>> + Send;
}

// ---------------------------------------------------------------------------
// Identity and access
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserStatus {
    Invited,
    Active,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MembershipStatus {
    Active,
    Suspended,
}

/// A linked user and everything needed to build a request principal.
#[derive(Debug, Clone)]
pub struct AccountRecord {
    pub user_id: UserId,
    pub email: String,
    pub display_name: String,
    pub status: UserStatus,
    pub sessions_revoked_before: Option<OffsetDateTime>,
    /// The token's `sid` was signed out through the API.
    pub session_revoked: bool,
    pub memberships: Vec<MembershipRecord>,
}

#[derive(Debug, Clone)]
pub struct MembershipRecord {
    pub membership_id: MembershipId,
    pub organization: Organization,
    pub status: MembershipStatus,
    pub all_branches: bool,
    pub branch_ids: Vec<BranchId>,
    pub role_codes: Vec<String>,
    /// Union of the roles' permission codes, as stored.
    pub permission_codes: Vec<String>,
    pub working_branch_id: Option<BranchId>,
}

/// A system role and its permissions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Role {
    pub code: String,
    pub name: String,
    pub description: String,
    pub permissions: Vec<String>,
}

/// A user's membership of the caller's organization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub user_id: UserId,
    pub membership_id: MembershipId,
    pub email: String,
    pub display_name: String,
    pub user_status: UserStatus,
    pub membership_status: MembershipStatus,
    /// Linked to an identity-provider account (has signed in at least once).
    pub linked: bool,
    pub roles: Vec<String>,
    pub all_branches: bool,
    pub branch_ids: Vec<BranchId>,
    /// Membership version; required to change access or status.
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// The newest invitation or password-reset email, if any was asked for.
    #[serde(default)]
    pub login_email: Option<LoginEmail>,
}

#[derive(Debug, Clone)]
pub struct InviteMember {
    pub email: String,
    pub display_name: String,
    pub access: MemberAccess,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberAccess {
    pub roles: Vec<String>,
    pub all_branches: bool,
    pub branch_ids: Vec<BranchId>,
}

pub trait IdentityStore: Send + Sync {
    /// Find the user linked to the token's issuer and subject. If none is linked and the
    /// token carries a *verified* email matching an invited user, link that user first
    /// (audited). Returns `None` when the account is not provisioned.
    fn resolve_account(
        &self,
        token: &VerifiedToken,
    ) -> impl Future<Output = AppResult<Option<AccountRecord>>> + Send;

    /// Store the selected working branch (already validated by the application).
    fn set_working_branch(
        &self,
        meta: &CommandMeta,
        membership: MembershipId,
        branch: BranchId,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// Reject further tokens for this identity-provider session.
    fn revoke_session(
        &self,
        meta: &CommandMeta,
        user: UserId,
        issuer: &str,
        session_id: &str,
    ) -> impl Future<Output = AppResult<()>> + Send;

    fn list_roles(&self) -> impl Future<Output = AppResult<Vec<Role>>> + Send;

    fn list_members(
        &self,
        org: OrganizationId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<Member>>> + Send;

    fn get_member(
        &self,
        org: OrganizationId,
        user: UserId,
    ) -> impl Future<Output = AppResult<Option<Member>>> + Send;

    /// Create the user if the email is new, then the membership with its roles and grants.
    fn invite_member(
        &self,
        meta: &CommandMeta,
        invite: &InviteMember,
    ) -> impl Future<Output = AppResult<Member>> + Send;

    /// Replace roles and branch scope. Fails if it would leave the organization without an
    /// active member able to manage users.
    fn set_member_access(
        &self,
        meta: &CommandMeta,
        user: UserId,
        expected_version: i32,
        access: &MemberAccess,
    ) -> impl Future<Output = AppResult<Member>> + Send;

    /// Same last-manager protection as `set_member_access`.
    fn set_membership_status(
        &self,
        meta: &CommandMeta,
        user: UserId,
        expected_version: i32,
        status: MembershipStatus,
        reason: Option<&str>,
    ) -> impl Future<Output = AppResult<Member>> + Send;

    /// Reject every token issued up to now for this member's user.
    fn revoke_user_sessions(
        &self,
        meta: &CommandMeta,
        user: UserId,
        reason: Option<&str>,
    ) -> impl Future<Output = AppResult<()>> + Send;
}

// ---------------------------------------------------------------------------
// Audit
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: uuid::Uuid,
    pub actor_type: String,
    pub actor_user_id: Option<UserId>,
    pub actor_label: Option<String>,
    pub session_id: Option<String>,
    pub action: String,
    pub object_type: String,
    pub object_id: Option<uuid::Uuid>,
    pub reason: Option<String>,
    pub changes: serde_json::Value,
    pub request_id: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default)]
pub struct AuditFilter {
    pub object_type: Option<String>,
    pub object_id: Option<uuid::Uuid>,
    pub actor_user_id: Option<UserId>,
}

pub trait AuditStore: Send + Sync {
    /// Newest first.
    fn list_audit_events(
        &self,
        org: OrganizationId,
        filter: &AuditFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<AuditEvent>>> + Send;
}
