//! Compliance and codes store (warehouse plan section 9).

use medina_domain::compliance::{Blocker, FeatureFlag, LabelKind, OrgCompliance, SiteCompliance};
use medina_domain::organization::BranchKind;
use medina_domain::shared::ids::{BranchId, OrganizationId};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgComplianceRecord {
    pub settings: OrgCompliance,
    pub version: i32,
    pub updated_by_name: Option<String>,
    pub updated_at: OffsetDateTime,
}

/// One setting's change, as written to history: canonical text, `None` for blank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingChange {
    pub setting: &'static str,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
}

/// A branch with its compliance details and flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteRecord {
    pub branch_id: BranchId,
    pub branch_code: String,
    pub branch_name: String,
    pub kind: BranchKind,
    pub active: bool,
    /// `None` until an admin or the demo seed saves the site's details.
    pub compliance: Option<SiteCompliance>,
    /// 0 while there are no details: the first save sends 0.
    pub version: i32,
    pub updated_by_name: Option<String>,
    pub updated_at: Option<OffsetDateTime>,
    /// Flags switched on.
    pub features: Vec<FeatureFlag>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: Uuid,
    pub branch_id: Option<BranchId>,
    pub branch_code: Option<String>,
    pub setting: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub reason: String,
    pub changed_by_name: Option<String>,
    pub changed_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    pub branch_id: Option<BranchId>,
    /// Exact key, such as `site.gln`.
    pub setting: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IssuedLabel {
    pub id: Uuid,
    pub branch_id: BranchId,
    pub kind: LabelKind,
    pub element_string: String,
    pub site_code: String,
    pub town: String,
    pub zone: Option<String>,
    pub sscc: Option<String>,
    pub demo: bool,
    pub issued_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub issued_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelFilter {
    pub branch_id: Option<BranchId>,
    /// Only labels issued in demo mode: the reprint list after go-live (plan 9.7).
    pub demo_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GoLiveRequest {
    pub id: Uuid,
    pub status: String,
    pub reason: String,
    pub requested_by: Uuid,
    pub requested_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub version: i32,
}

/// A decision on a go-live request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoLiveStep {
    /// Another admin: the checklist runs again under lock; when clean, `gs1.mode` becomes live.
    Approve,
    Reject,
    /// The requester takes it back.
    Withdraw,
}

pub trait ComplianceStore: Send + Sync {
    /// The organization's settings; demo defaults when nothing was saved yet.
    fn org_compliance(
        &self,
        org: OrganizationId,
    ) -> impl Future<Output = AppResult<OrgComplianceRecord>> + Send;

    /// Writes `new` and one history row per change, at `expected_version`.
    fn update_org_compliance(
        &self,
        meta: &CommandMeta,
        expected_version: i32,
        new: &OrgCompliance,
        changes: &[SettingChange],
        reason: &str,
    ) -> impl Future<Output = AppResult<OrgComplianceRecord>> + Send;

    fn list_sites(
        &self,
        org: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<SiteRecord>>> + Send;

    fn get_site(
        &self,
        org: OrganizationId,
        branch: BranchId,
    ) -> impl Future<Output = AppResult<Option<SiteRecord>>> + Send;

    /// Saves a site's details (version 0 creates them), with history. A shared GLN, eTIMS ID or
    /// site code is `DUPLICATE_GLN`, `DUPLICATE_ETIMS_ID` or `DUPLICATE_SITE_CODE`.
    fn save_site(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        expected_version: i32,
        new: &SiteCompliance,
        changes: &[SettingChange],
        reason: &str,
    ) -> impl Future<Output = AppResult<SiteRecord>> + Send;

    /// Switches a flag, with history; switching to its current state changes nothing.
    fn set_feature(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        flag: FeatureFlag,
        enabled: bool,
        reason: &str,
    ) -> impl Future<Output = AppResult<SiteRecord>> + Send;

    fn history(
        &self,
        org: OrganizationId,
        filter: &HistoryFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<HistoryEntry>>> + Send;

    /// Issues a label from the codes in force, under the organization's lock (an SSCC takes the
    /// next serial and moves the counter up).
    fn issue_label(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        kind: LabelKind,
        zone: Option<&str>,
    ) -> impl Future<Output = AppResult<IssuedLabel>> + Send;

    fn get_label(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<IssuedLabel>>> + Send;

    fn list_labels(
        &self,
        org: OrganizationId,
        filter: &LabelFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<IssuedLabel>>> + Send;

    /// What stops going live now (plan 9.6).
    fn go_live_blockers(
        &self,
        org: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<Blocker>>> + Send;

    fn pending_go_live(
        &self,
        org: OrganizationId,
    ) -> impl Future<Output = AppResult<Option<GoLiveRequest>>> + Send;

    /// Asks to go live: refused with `GO_LIVE_BLOCKED` while the checklist fails, with
    /// `INVALID_STATE` when already live, and `GO_LIVE_PENDING` when a request is open.
    fn request_go_live(
        &self,
        meta: &CommandMeta,
        reason: &str,
    ) -> impl Future<Output = AppResult<GoLiveRequest>> + Send;

    fn decide_go_live(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: GoLiveStep,
        comment: Option<&str>,
    ) -> impl Future<Output = AppResult<GoLiveRequest>> + Send;
}
