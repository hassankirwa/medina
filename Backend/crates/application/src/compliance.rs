//! Compliance and codes (warehouse plan section 9): reading needs `compliance.read` (admin,
//! quality, finance, director, auditor); changing needs `compliance.manage` (admin). The demo
//! status and barcode parsing are open to every member: the banner shows on every screen.

use medina_domain::compliance::{
    Blocker, DEMO_WATERMARK, FeatureFlag, Gs1Mode, LabelKind, OrgSetting, SiteCompliance, SiteField,
};
use medina_domain::gs1::{self, Gs1Error};
use medina_domain::identity::Permission;
use medina_domain::organization::BranchKind;
use medina_domain::settings;
use medina_domain::shared::ids::BranchId;
use uuid::Uuid;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::compliance::{
    ComplianceStore, GoLiveRequest, GoLiveStep, HistoryEntry, HistoryFilter, IssuedLabel,
    LabelFilter, OrgComplianceRecord, SettingChange, SiteRecord,
};

fn require_reader(p: &Principal) -> AppResult<()> {
    p.require(Permission::ComplianceRead)
        .or_else(|_| p.require(Permission::ComplianceManage))
}

fn reason(raw: Option<&str>) -> AppResult<String> {
    Ok(settings::comment("reason", raw)?)
}

/// What every screen needs for the demo banner and watermark (plan 9.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplianceStatus {
    pub mode: Gs1Mode,
    /// Set while in demo mode.
    pub watermark: Option<&'static str>,
}

pub async fn status<S: ComplianceStore>(store: &S, p: &Principal) -> AppResult<ComplianceStatus> {
    let mode = store
        .org_compliance(p.organization_id())
        .await?
        .settings
        .gs1_mode;
    Ok(ComplianceStatus {
        mode,
        watermark: (mode == Gs1Mode::Demo).then_some(DEMO_WATERMARK),
    })
}

pub async fn get_settings<S: ComplianceStore>(
    store: &S,
    p: &Principal,
) -> AppResult<OrgComplianceRecord> {
    require_reader(p)?;
    store.org_compliance(p.organization_id()).await
}

/// Changes organization settings: `changes` are `(key, value)` as text. All are checked
/// before anything is written; every changed key gets its own history row.
pub async fn update_settings<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    expected_version: i32,
    changes: &[(String, String)],
    why: Option<&str>,
) -> AppResult<OrgComplianceRecord> {
    p.require(Permission::ComplianceManage)?;
    let why = reason(why)?;
    let current = store.org_compliance(p.organization_id()).await?;
    let mut next = current.settings.clone();
    let mut errors = Vec::new();
    let mut keys = Vec::new();
    for (key, value) in changes {
        let field = format!("changes.{key}");
        match key.as_str() {
            "gs1.mode" => errors.push(settings_error(&field, "changes only through going live")),
            "gs1.sscc_next_serial" => {
                errors.push(settings_error(&field, "moves only when an SSCC is issued"));
            }
            _ => match key.parse::<OrgSetting>() {
                Err(_) => errors.push(settings_error(&field, "is not a setting")),
                Ok(k) => match next.set(k, value) {
                    Ok(()) => keys.push(k),
                    Err(e) => errors.push(settings_error(&field, &e.message)),
                },
            },
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }
    next.check()
        .map_err(|e| AppError::from(settings_error(&format!("changes.{}", e.field), &e.message)))?;
    let diff: Vec<SettingChange> = OrgSetting::ALL
        .iter()
        .filter(|k| keys.contains(k))
        .filter_map(|k| {
            let (old, new) = (current.settings.get(*k), next.get(*k));
            (old != new).then(|| SettingChange {
                setting: k.as_str(),
                old_value: Some(old),
                new_value: Some(new),
            })
        })
        .collect();
    if diff.is_empty() {
        return Err(AppError::field("changes", "no setting would change"));
    }
    store
        .update_org_compliance(
            &p.command(request_id, None),
            expected_version,
            &next,
            &diff,
            &why,
        )
        .await
}

fn settings_error(field: &str, message: &str) -> settings::SettingsError {
    settings::SettingsError {
        field: field.to_owned(),
        message: message.to_owned(),
    }
}

pub async fn list_sites<S: ComplianceStore>(
    store: &S,
    p: &Principal,
) -> AppResult<Vec<SiteRecord>> {
    require_reader(p)?;
    store.list_sites(p.organization_id()).await
}

pub async fn get_site<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    branch: BranchId,
) -> AppResult<SiteRecord> {
    require_reader(p)?;
    store
        .get_site(p.organization_id(), branch)
        .await?
        .ok_or(AppError::NotFound("branch"))
}

/// Saves a site's details from `(field, value)` text; blank clears an optional field.
/// The main warehouse does not sell (D15); every branch does and needs an eTIMS ID.
pub async fn save_site<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    branch: BranchId,
    expected_version: i32,
    changes: &[(String, String)],
    why: Option<&str>,
) -> AppResult<SiteRecord> {
    p.require(Permission::ComplianceManage)?;
    let why = reason(why)?;
    let site = store
        .get_site(p.organization_id(), branch)
        .await?
        .ok_or(AppError::NotFound("branch"))?;
    let before = site.compliance.clone().unwrap_or_default();
    let mut next = before.clone();
    let mut errors = Vec::new();
    for (key, value) in changes {
        let field = format!("changes.{key}");
        match key.parse::<SiteField>() {
            Err(_) => errors.push(settings_error(&field, "is not a site field")),
            Ok(f) => {
                if let Err(e) = next.set(f, value) {
                    errors.push(settings_error(&field, &e.message));
                }
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }
    let is_main = site.kind == BranchKind::MainWarehouse;
    next.check(is_main, !is_main)
        .map_err(|e| AppError::from(settings_error(&format!("changes.{}", e.field), &e.message)))?;
    let diff = site_diff(site.compliance.as_ref(), &next);
    if diff.is_empty() {
        return Err(AppError::field("changes", "no field would change"));
    }
    store
        .save_site(
            &p.command(request_id, None),
            branch,
            expected_version,
            &next,
            &diff,
            &why,
        )
        .await
}

/// Every field that differs; all of them when the site had no details before.
pub fn site_diff(before: Option<&SiteCompliance>, after: &SiteCompliance) -> Vec<SettingChange> {
    SiteField::ALL
        .iter()
        .filter_map(|f| {
            let old = before.and_then(|b| b.get(*f));
            let new = after.get(*f);
            (old != new).then(|| SettingChange {
                setting: f.as_str(),
                old_value: old,
                new_value: new,
            })
        })
        .collect()
}

pub async fn set_feature<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    branch: BranchId,
    flag: &str,
    enabled: bool,
    why: Option<&str>,
) -> AppResult<SiteRecord> {
    p.require(Permission::ComplianceManage)?;
    let why = reason(why)?;
    let flag: FeatureFlag = flag
        .parse()
        .map_err(|_| AppError::field("flag", "is not a feature flag"))?;
    store
        .get_site(p.organization_id(), branch)
        .await?
        .ok_or(AppError::NotFound("branch"))?;
    store
        .set_feature(&p.command(request_id, None), branch, flag, enabled, &why)
        .await
}

pub async fn history<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    filter: &HistoryFilter,
    page: Page,
) -> AppResult<Paged<HistoryEntry>> {
    require_reader(p)?;
    store.history(p.organization_id(), filter, page).await
}

pub async fn issue_label<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    branch: BranchId,
    kind: &str,
    zone: Option<&str>,
) -> AppResult<IssuedLabel> {
    let kind: LabelKind = kind
        .parse()
        .map_err(|_| AppError::field("kind", "must be one of: ship_to, zone, sscc"))?;
    // Zone signs are part of setting up a site's bins (plan 13): whoever manages the site's
    // bins may issue them. Ship-to and SSCC labels stay with compliance.
    if kind != LabelKind::Zone
        || p.require_at(Permission::WarehouseBinsManage, branch)
            .is_err()
    {
        p.require(Permission::ComplianceManage)?;
    }
    store
        .issue_label(
            &p.command(request_id, Some(idempotency)),
            branch,
            kind,
            zone,
        )
        .await
}

pub async fn get_label<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    id: Uuid,
) -> AppResult<IssuedLabel> {
    require_reader(p)?;
    store
        .get_label(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("label"))
}

/// An issued label to print: for compliance readers, and for label printers at its site.
pub async fn printable_label<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    id: Uuid,
) -> AppResult<IssuedLabel> {
    let label = store
        .get_label(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("label"))?;
    if require_reader(p).is_err() {
        p.require_at(Permission::WarehouseLabelsPrint, label.branch_id)
            .map_err(|_| AppError::NotFound("label"))?;
    }
    Ok(label)
}

pub async fn list_labels<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    filter: &LabelFilter,
    page: Page,
) -> AppResult<Paged<IssuedLabel>> {
    require_reader(p)?;
    store.list_labels(p.organization_id(), filter, page).await
}

/// The go-live checklist: what blocks it and any open request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoLiveChecklist {
    pub mode: Gs1Mode,
    pub blockers: Vec<Blocker>,
    pub pending: Option<GoLiveRequest>,
}

pub async fn go_live_checklist<S: ComplianceStore>(
    store: &S,
    p: &Principal,
) -> AppResult<GoLiveChecklist> {
    require_reader(p)?;
    let org = p.organization_id();
    Ok(GoLiveChecklist {
        mode: store.org_compliance(org).await?.settings.gs1_mode,
        blockers: store.go_live_blockers(org).await?,
        pending: store.pending_go_live(org).await?,
    })
}

pub async fn request_go_live<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    why: Option<&str>,
) -> AppResult<GoLiveRequest> {
    p.require(Permission::ComplianceManage)?;
    let why = reason(why)?;
    store
        .request_go_live(&p.command(request_id, Some(idempotency)), &why)
        .await
}

#[allow(clippy::too_many_arguments)]
pub async fn decide_go_live<S: ComplianceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    step: GoLiveStep,
    comment: Option<&str>,
) -> AppResult<GoLiveRequest> {
    p.require(Permission::ComplianceManage)?;
    let comment = match step {
        GoLiveStep::Reject => Some(settings::comment("comment", comment)?),
        _ => settings::optional_comment("comment", comment)?,
    };
    store
        .decide_go_live(
            &p.command(request_id, Some(idempotency)),
            id,
            expected_version,
            step,
            comment.as_deref(),
        )
        .await
}

/// One field read from a scan, for showing back to a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedField {
    pub ai: &'static str,
    pub title: &'static str,
    pub value: String,
    /// For dates: the day meant, as YYYY-MM-DD.
    pub date: Option<String>,
}

/// Parses a scan or typed GS1 string through the one GS1 module. Any member may.
pub fn parse_barcode(text: &str, reference_year: i32) -> AppResult<(String, Vec<ParsedField>)> {
    let parsed = gs1::parse(text).map_err(|e: Gs1Error| AppError::InvalidValue {
        code: "GS1_INVALID",
        field: "text".into(),
        message: e.to_string(),
    })?;
    let fields = parsed
        .elements
        .iter()
        .map(|e| ParsedField {
            ai: e.ai.code,
            title: e.ai.title,
            value: e.value.clone(),
            date: matches!(e.ai.code, "11" | "13" | "15" | "16" | "17")
                .then(|| gs1::Gs1Date::parse(&e.value, reference_year).ok())
                .flatten()
                .map(|d| d.date().to_string()),
        })
        .collect();
    Ok((parsed.to_human(), fields))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsed_dates_are_resolved() {
        let (human, fields) =
            parse_barcode("]d2010952123400101017271100\u{1d}", 2026).expect("parses");
        assert_eq!(human, "(01)09521234001010(17)271100");
        assert_eq!(fields[1].date.as_deref(), Some("2027-11-30"));
        let err = parse_barcode("(01)09521234001011", 2026).unwrap_err();
        assert!(matches!(
            err,
            AppError::InvalidValue {
                code: "GS1_INVALID",
                ..
            }
        ));
    }

    #[test]
    fn a_first_save_records_every_field() {
        let mut s = SiteCompliance::default();
        s.set(SiteField::SiteCode, "NKU").unwrap();
        s.set(SiteField::Town, "Nakuru").unwrap();
        let all = site_diff(None, &s);
        assert_eq!(
            all.iter().map(|c| c.setting).collect::<Vec<_>>(),
            ["site.site_code", "site.town"]
        );
        let mut t = s.clone();
        t.set(SiteField::Gln, "9521234000112").unwrap();
        let one = site_diff(Some(&s), &t);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].old_value, None);
        assert_eq!(one[0].new_value.as_deref(), Some("9521234000112"));
    }
}
