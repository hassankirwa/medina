//! HTTP request/response shapes. Kept separate from application and database types.

pub mod catalogue;
pub mod collections;
pub mod counts;
pub mod credit;
pub mod credit_notes;
pub mod customer_hub;
pub mod customer_import;
pub mod customer_payments;
pub mod customers;
pub mod delivery;
pub mod employee_import;
pub mod finance;
pub mod finance_settings;
pub mod fulfilment;
pub mod imports;
pub mod inventory;
pub mod invoices;
pub mod month_end;
pub mod opening_invoices;
pub mod payables;
pub mod payment_runs;
pub mod price_agreements;
pub mod prices;
pub mod pricing;
pub mod procurement;
pub mod products;
pub mod purchase_order_emails;
pub mod purchase_orders;
pub mod receivables;
pub mod receiving;
pub mod sales_orders;
pub mod search;
pub mod statement_runs;
pub mod statements;
pub mod supplier_bills;
pub mod supplier_import;
pub mod tasks;
pub mod telesales;
pub mod transfers;
pub mod vat_relief;
pub mod write_offs;

use medina_application::identity::{BranchAccess, Workspace};
use medina_application::ports::login_emails::{LoginEmail, LoginEmailPurpose, LoginEmailStatus};
use medina_application::ports::store::{
    AuditEvent, Branch, Location, Member, MembershipStatus, Organization, Role, UserStatus,
};
use medina_domain::organization::{BranchKind, LocationType};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BranchKindDto {
    MainWarehouse,
    Branch,
}

impl From<BranchKind> for BranchKindDto {
    fn from(k: BranchKind) -> Self {
        match k {
            BranchKind::MainWarehouse => Self::MainWarehouse,
            BranchKind::Branch => Self::Branch,
        }
    }
}

impl From<BranchKindDto> for BranchKind {
    fn from(k: BranchKindDto) -> Self {
        match k {
            BranchKindDto::MainWarehouse => Self::MainWarehouse,
            BranchKindDto::Branch => Self::Branch,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LocationTypeDto {
    Warehouse,
    Store,
    Bin,
    Transit,
    Dispatch,
}

impl From<LocationType> for LocationTypeDto {
    fn from(t: LocationType) -> Self {
        match t {
            LocationType::Warehouse => Self::Warehouse,
            LocationType::Store => Self::Store,
            LocationType::Bin => Self::Bin,
            LocationType::Transit => Self::Transit,
            LocationType::Dispatch => Self::Dispatch,
        }
    }
}

impl From<LocationTypeDto> for LocationType {
    fn from(t: LocationTypeDto) -> Self {
        match t {
            LocationTypeDto::Warehouse => Self::Warehouse,
            LocationTypeDto::Store => Self::Store,
            LocationTypeDto::Bin => Self::Bin,
            LocationTypeDto::Transit => Self::Transit,
            LocationTypeDto::Dispatch => Self::Dispatch,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OrganizationDto {
    pub id: Uuid,
    pub code: String,
    pub name: String,
}

impl From<Organization> for OrganizationDto {
    fn from(o: Organization) -> Self {
        Self {
            id: o.id.as_uuid(),
            code: o.code,
            name: o.name,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BranchDto {
    pub id: Uuid,
    #[schema(example = "MAIN")]
    pub code: String,
    pub name: String,
    pub kind: BranchKindDto,
    #[schema(example = "Africa/Nairobi")]
    pub timezone: String,
    pub active: bool,
    /// Send back as `expected_version` when editing.
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl From<Branch> for BranchDto {
    fn from(b: Branch) -> Self {
        Self {
            id: b.id.as_uuid(),
            code: b.code,
            name: b.name,
            kind: b.kind.into(),
            timezone: b.timezone,
            active: b.active,
            version: b.version,
            created_at: b.created_at,
            updated_at: b.updated_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LocationDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub parent_location_id: Option<Uuid>,
    #[schema(example = "MAIN.STORE")]
    pub code: String,
    pub name: String,
    pub location_type: LocationTypeDto,
    pub active: bool,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl From<Location> for LocationDto {
    fn from(l: Location) -> Self {
        Self {
            id: l.id.as_uuid(),
            branch_id: l.branch_id.as_uuid(),
            parent_location_id: l.parent_location_id.map(|p| p.as_uuid()),
            code: l.code,
            name: l.name,
            location_type: l.location_type.into(),
            active: l.active,
            version: l.version,
            created_at: l.created_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BranchAccessDto {
    pub branch: BranchDto,
    /// Branch-scoped permissions the caller can use at this branch.
    #[schema(example = json!(["inventory.stock.read", "sales.order.confirm"]))]
    pub permissions: Vec<String>,
}

impl From<BranchAccess> for BranchAccessDto {
    fn from(a: BranchAccess) -> Self {
        Self {
            branch: a.branch.into(),
            permissions: a.permissions.into_iter().map(str::to_owned).collect(),
        }
    }
}

/// The signed-in user's workspace.
#[derive(Debug, Serialize, ToSchema)]
pub struct MeResponse {
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub organization: OrganizationDto,
    #[schema(example = json!(["telesales_agent"]))]
    pub roles: Vec<String>,
    /// Organization-scoped permissions (not tied to a branch).
    pub organization_permissions: Vec<String>,
    /// True when the user may work in every branch, including future ones.
    pub all_branches: bool,
    pub branches: Vec<BranchAccessDto>,
    /// Selected working branch; null until chosen or if it is no longer accessible.
    pub working_branch_id: Option<Uuid>,
}

impl From<Workspace> for MeResponse {
    fn from(w: Workspace) -> Self {
        Self {
            user_id: w.user_id.as_uuid(),
            email: w.email,
            display_name: w.display_name,
            organization: w.organization.into(),
            roles: w.roles,
            organization_permissions: w
                .organization_permissions
                .into_iter()
                .map(str::to_owned)
                .collect(),
            all_branches: w.all_branches,
            branches: w.branches.into_iter().map(Into::into).collect(),
            working_branch_id: w.working_branch_id.map(|b| b.as_uuid()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RoleDto {
    #[schema(example = "telesales_agent")]
    pub code: String,
    pub name: String,
    pub description: String,
    pub permissions: Vec<String>,
}

impl From<Role> for RoleDto {
    fn from(r: Role) -> Self {
        Self {
            code: r.code,
            name: r.name,
            description: r.description,
            permissions: r.permissions,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UserStatusDto {
    /// Invited; links to a Keycloak account at first sign-in with the same verified email.
    Invited,
    Active,
    Disabled,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MembershipStatusDto {
    Active,
    Suspended,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MemberDto {
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub user_status: UserStatusDto,
    pub membership_status: MembershipStatusDto,
    /// Has signed in through Keycloak at least once.
    pub linked: bool,
    pub roles: Vec<String>,
    pub all_branches: bool,
    pub branch_ids: Vec<Uuid>,
    /// Send back as `expected_version` when changing access or status.
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// The newest invitation or password-reset email; null when none was asked for.
    pub login_email: Option<LoginEmailDto>,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoginEmailPurposeDto {
    Invitation,
    PasswordReset,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoginEmailStatusDto {
    /// Waiting to go out, or being retried.
    Pending,
    Sent,
    Failed,
}

/// An email with a link to choose a password. The link itself is never kept or returned.
#[derive(Debug, Serialize, ToSchema)]
pub struct LoginEmailDto {
    pub purpose: LoginEmailPurposeDto,
    pub status: LoginEmailStatusDto,
    /// Why it failed.
    pub error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
}

impl From<LoginEmail> for LoginEmailDto {
    fn from(e: LoginEmail) -> Self {
        Self {
            purpose: match e.purpose {
                LoginEmailPurpose::Invitation => LoginEmailPurposeDto::Invitation,
                LoginEmailPurpose::PasswordReset => LoginEmailPurposeDto::PasswordReset,
            },
            status: match e.status {
                LoginEmailStatus::Pending => LoginEmailStatusDto::Pending,
                LoginEmailStatus::Sent => LoginEmailStatusDto::Sent,
                LoginEmailStatus::Failed => LoginEmailStatusDto::Failed,
            },
            error: e.error,
            requested_at: e.requested_at,
            finished_at: e.finished_at,
        }
    }
}

impl From<Member> for MemberDto {
    fn from(m: Member) -> Self {
        Self {
            user_id: m.user_id.as_uuid(),
            email: m.email,
            display_name: m.display_name,
            user_status: match m.user_status {
                UserStatus::Invited => UserStatusDto::Invited,
                UserStatus::Active => UserStatusDto::Active,
                UserStatus::Disabled => UserStatusDto::Disabled,
            },
            membership_status: match m.membership_status {
                MembershipStatus::Active => MembershipStatusDto::Active,
                MembershipStatus::Suspended => MembershipStatusDto::Suspended,
            },
            linked: m.linked,
            roles: m.roles,
            all_branches: m.all_branches,
            branch_ids: m.branch_ids.into_iter().map(|b| b.as_uuid()).collect(),
            version: m.version,
            created_at: m.created_at,
            login_email: m.login_email.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MemberPage {
    pub items: Vec<MemberDto>,
    /// Whether Medina can email invitations and password resets here.
    pub login_emails_enabled: bool,
    /// Pass as `after` to fetch the next page; null on the last page.
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuditEventDto {
    pub id: Uuid,
    /// `user`, `service` or `operator_cli`.
    pub actor_type: String,
    pub actor_user_id: Option<Uuid>,
    pub actor_label: Option<String>,
    pub session_id: Option<String>,
    #[schema(example = "identity.member.access_changed")]
    pub action: String,
    pub object_type: String,
    pub object_id: Option<Uuid>,
    pub reason: Option<String>,
    #[schema(value_type = Object)]
    pub changes: serde_json::Value,
    pub request_id: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: OffsetDateTime,
}

impl From<AuditEvent> for AuditEventDto {
    fn from(e: AuditEvent) -> Self {
        Self {
            id: e.id,
            actor_type: e.actor_type,
            actor_user_id: e.actor_user_id.map(|u| u.as_uuid()),
            actor_label: e.actor_label,
            session_id: e.session_id,
            action: e.action,
            object_type: e.object_type,
            object_id: e.object_id,
            reason: e.reason,
            changes: e.changes,
            request_id: e.request_id,
            occurred_at: e.occurred_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuditEventPage {
    pub items: Vec<AuditEventDto>,
    pub next_cursor: Option<Uuid>,
}
