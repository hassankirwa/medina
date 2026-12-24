//! Compliance and codes DTOs (warehouse plan section 9). Every setting value travels as text.

use std::collections::BTreeMap;

use medina_application::compliance::{ComplianceStatus, GoLiveChecklist, ParsedField};
use medina_application::ports::compliance::{
    GoLiveRequest, HistoryEntry, IssuedLabel, OrgComplianceRecord, SiteRecord,
};
use medina_domain::compliance::{Blocker, OrgSetting, SiteField};
use medina_domain::organization::BranchKind;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// Shown on every screen: `demo` means the banner and the "DEMO – NOT FOR REAL STOCK" mark.
#[derive(Debug, Serialize, ToSchema)]
pub struct ComplianceStatusDto {
    /// `demo` or `live`.
    pub mode: String,
    pub watermark: Option<String>,
}

impl From<ComplianceStatus> for ComplianceStatusDto {
    fn from(s: ComplianceStatus) -> Self {
        Self {
            mode: s.mode.as_str().into(),
            watermark: s.watermark.map(Into::into),
        }
    }
}

/// The organization's settings by key, such as `gs1.company_prefix` → `9521234`.
/// `gs1.mode` and `gs1.sscc_next_serial` are read-only.
#[derive(Debug, Serialize, ToSchema)]
pub struct ComplianceSettingsDto {
    pub values: BTreeMap<String, String>,
    pub version: i32,
    pub updated_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl From<OrgComplianceRecord> for ComplianceSettingsDto {
    fn from(r: OrgComplianceRecord) -> Self {
        let mut values: BTreeMap<String, String> = OrgSetting::ALL
            .iter()
            .map(|k| (k.as_str().to_owned(), r.settings.get(*k)))
            .collect();
        values.insert("gs1.mode".into(), r.settings.gs1_mode.as_str().into());
        values.insert(
            "gs1.sscc_next_serial".into(),
            r.settings.sscc_next_serial.to_string(),
        );
        Self {
            values,
            version: r.version,
            updated_by_name: r.updated_by_name,
            updated_at: r.updated_at,
        }
    }
}

/// Settings to change, by key, with why. All are checked before any is saved.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UpdateComplianceSettingsRequest {
    pub expected_version: i32,
    pub changes: BTreeMap<String, String>,
    /// Why (required, 1-1000 characters). Kept with every change in the history.
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SiteComplianceDto {
    pub branch_id: Uuid,
    pub branch_code: String,
    pub branch_name: String,
    /// `main_warehouse` (does not sell) or `branch`.
    pub kind: String,
    pub active: bool,
    /// Site fields by key, such as `site.gln`; empty until details are saved.
    pub values: BTreeMap<String, String>,
    /// 0 until details are saved: send it as `expected_version` on the first save.
    pub version: i32,
    pub updated_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
    /// Feature flags switched on at this site.
    pub features: Vec<String>,
}

impl From<SiteRecord> for SiteComplianceDto {
    fn from(s: SiteRecord) -> Self {
        let values = s
            .compliance
            .as_ref()
            .map(|c| {
                SiteField::ALL
                    .iter()
                    .filter_map(|f| c.get(*f).map(|v| (f.as_str().to_owned(), v)))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            branch_id: s.branch_id.as_uuid(),
            branch_code: s.branch_code,
            branch_name: s.branch_name,
            kind: match s.kind {
                BranchKind::MainWarehouse => "main_warehouse",
                BranchKind::Branch => "branch",
            }
            .into(),
            active: s.active,
            values,
            version: s.version,
            updated_by_name: s.updated_by_name,
            updated_at: s.updated_at,
            features: s.features.iter().map(|f| f.as_str().to_owned()).collect(),
        }
    }
}

/// Site fields to change, by key (`site.gln`…); a blank value clears an optional field.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UpdateSiteComplianceRequest {
    pub expected_version: i32,
    pub changes: BTreeMap<String, String>,
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SetFeatureRequest {
    pub enabled: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ComplianceHistoryDto {
    pub id: Uuid,
    pub branch_id: Option<Uuid>,
    pub branch_code: Option<String>,
    pub setting: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub reason: String,
    pub changed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub changed_at: OffsetDateTime,
}

impl From<HistoryEntry> for ComplianceHistoryDto {
    fn from(h: HistoryEntry) -> Self {
        Self {
            id: h.id,
            branch_id: h.branch_id.map(|b| b.as_uuid()),
            branch_code: h.branch_code,
            setting: h.setting,
            old_value: h.old_value,
            new_value: h.new_value,
            reason: h.reason,
            changed_by_name: h.changed_by_name,
            changed_at: h.changed_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ComplianceHistoryPage {
    pub items: Vec<ComplianceHistoryDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct IssueLabelRequest {
    pub branch_id: Uuid,
    /// `ship_to`, `zone` or `sscc`.
    pub kind: String,
    /// The zone for a zone sign, such as `H1-QUAR`.
    pub zone: Option<String>,
}

/// A label as issued: its codes never change afterwards.
#[derive(Debug, Serialize, ToSchema)]
pub struct IssuedLabelDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub kind: String,
    /// Human-readable element string, such as `(410)9521234000112`.
    pub element_string: String,
    pub site_code: String,
    pub town: String,
    pub zone: Option<String>,
    pub sscc: Option<String>,
    /// Issued in demo mode: printed with "DEMO – NOT FOR REAL STOCK".
    pub demo: bool,
    pub issued_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub issued_at: OffsetDateTime,
}

impl From<IssuedLabel> for IssuedLabelDto {
    fn from(l: IssuedLabel) -> Self {
        Self {
            id: l.id,
            branch_id: l.branch_id.as_uuid(),
            kind: l.kind.as_str().into(),
            element_string: l.element_string,
            site_code: l.site_code,
            town: l.town,
            zone: l.zone,
            sscc: l.sscc,
            demo: l.demo,
            issued_by_name: l.issued_by_name,
            issued_at: l.issued_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssuedLabelPage {
    pub items: Vec<IssuedLabelDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GoLiveBlockerDto {
    /// Stable code, such as `DEMO_PREFIX`, `DEMO_GLN`, `LICENCE_MISSING`.
    pub code: String,
    /// The branch code it is about, if any.
    pub site: Option<String>,
    pub message: String,
}

impl From<Blocker> for GoLiveBlockerDto {
    fn from(b: Blocker) -> Self {
        Self {
            code: b.code.into(),
            site: b.site,
            message: b.message,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GoLiveRequestDto {
    pub id: Uuid,
    /// `pending`, `approved`, `rejected` or `withdrawn`.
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

impl From<GoLiveRequest> for GoLiveRequestDto {
    fn from(g: GoLiveRequest) -> Self {
        Self {
            id: g.id,
            status: g.status,
            reason: g.reason,
            requested_by: g.requested_by,
            requested_by_name: g.requested_by_name,
            requested_at: g.requested_at,
            decided_by_name: g.decided_by_name,
            decided_at: g.decided_at,
            decision_comment: g.decision_comment,
            version: g.version,
        }
    }
}

/// The go-live checklist: going live is refused while `blockers` is not empty.
#[derive(Debug, Serialize, ToSchema)]
pub struct GoLiveChecklistDto {
    pub mode: String,
    pub blockers: Vec<GoLiveBlockerDto>,
    pub pending: Option<GoLiveRequestDto>,
}

impl From<GoLiveChecklist> for GoLiveChecklistDto {
    fn from(c: GoLiveChecklist) -> Self {
        Self {
            mode: c.mode.as_str().into(),
            blockers: c.blockers.into_iter().map(Into::into).collect(),
            pending: c.pending.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct GoLiveRequestBody {
    pub reason: Option<String>,
}

/// A decision on a go-live request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoLiveStepDto {
    Approve,
    Reject,
    Withdraw,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct GoLiveStepRequest {
    pub expected_version: i32,
    /// Required to reject.
    pub comment: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ParseBarcodeRequest {
    /// What the scanner sent (FNC1 as ASCII 29) or a human-readable string with brackets.
    pub text: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ParsedFieldDto {
    pub ai: String,
    pub title: String,
    pub value: String,
    /// For dates, the day meant (a `00` day is the month's last), as YYYY-MM-DD.
    pub date: Option<String>,
}

impl From<ParsedField> for ParsedFieldDto {
    fn from(f: ParsedField) -> Self {
        Self {
            ai: f.ai.into(),
            title: f.title.into(),
            value: f.value,
            date: f.date,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ParsedBarcodeDto {
    pub element_string: String,
    pub fields: Vec<ParsedFieldDto>,
}
