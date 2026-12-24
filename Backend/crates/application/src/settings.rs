//! Governed settings (ADR 0007): `pricing` (BD-04) here; `finance_accounts` and `finance_tax`
//! in [`crate::finance_settings`].
//!
//! - Read with the key's propose or approve permission (`pricing.manage`, `pricing.approve`).
//! - Draft, edit, submit and withdraw with the propose permission; a proposal needs a comment.
//! - Approve or reject with the approve permission, never by someone who drafted, edited or
//!   submitted the proposal (`SELF_APPROVAL`); a rejection needs a comment.
//! - The approved proposal is the version in force from its approval. Nothing is in force
//!   until someone approves one: [`effective_pricing`] refuses (`PRICING_SETTINGS_NOT_APPROVED`).

use medina_domain::identity::Permission;
use medina_domain::settings::{
    PricingInput, PricingSettings, ProposalAction, SettingKey, comment, optional_comment,
};
use medina_domain::shared::ids::{OrganizationId, SettingProposalId};
use serde_json::{Value, json};

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::settings::{
    NewProposal, ProposalChanges, ProposalPage, ProposalStep, SettingProposal, SettingsStore,
};

/// Who may propose and who may decide a key's changes.
pub fn permissions(key: SettingKey) -> (Permission, Permission) {
    match key {
        SettingKey::Pricing => (Permission::PricingManage, Permission::PricingApprove),
        SettingKey::FinanceAccounts
        | SettingKey::FinanceTax
        | SettingKey::FinanceInvoicing
        | SettingKey::OrganizationDocuments
        | SettingKey::FinanceCreditControl
        | SettingKey::BranchPaymentAccounts => {
            (Permission::FinanceManage, Permission::FinanceApprove)
        }
    }
}

pub(crate) fn require_read(principal: &Principal, key: SettingKey) -> AppResult<()> {
    let (propose, approve) = permissions(key);
    // The auditor reads finance's settings without changing them.
    let reader = matches!(
        key,
        SettingKey::FinanceAccounts
            | SettingKey::FinanceTax
            | SettingKey::FinanceInvoicing
            | SettingKey::OrganizationDocuments
            | SettingKey::FinanceCreditControl
            | SettingKey::BranchPaymentAccounts
    ) && principal.access.has(Permission::FinanceRead);
    if reader || principal.access.has(propose) || principal.access.has(approve) {
        Ok(())
    } else {
        Err(AppError::Forbidden(format!(
            "missing permission {propose} or {approve}"
        )))
    }
}

/// The canonical stored value of the pricing setting.
pub fn pricing_value(settings: &PricingSettings) -> Value {
    let i = settings.to_input();
    json!({
        "markup_basis": i.markup_basis,
        "min_markup_main_to_branch": i.min_markup_main_to_branch,
        "min_markup_branch_selling": i.min_markup_branch_selling,
        "margin_flag_below": i.margin_flag_below,
        "rounding": i.rounding,
    })
}

/// The pricing setting of a stored value; a value that does not read is a bug.
pub fn pricing_of(value: &Value) -> AppResult<PricingSettings> {
    let text = |f: &str| {
        value
            .get(f)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| AppError::internal(format!("stored pricing setting lacks {f}")))
    };
    let input = PricingInput {
        markup_basis: text("markup_basis")?,
        min_markup_main_to_branch: text("min_markup_main_to_branch")?,
        min_markup_branch_selling: text("min_markup_branch_selling")?,
        margin_flag_below: text("margin_flag_below")?,
        rounding: text("rounding")?,
    };
    PricingSettings::parse("", &input)
        .map_err(|e| AppError::internal(format!("stored pricing setting does not read: {e:?}")))
}

/// The pricing setting in force. Anything that prices refuses to run without one (BD-04).
pub async fn effective_pricing<S: SettingsStore>(
    store: &S,
    organization: OrganizationId,
) -> AppResult<(SettingProposal, PricingSettings)> {
    let version = store
        .effective(organization, SettingKey::Pricing)
        .await?
        .ok_or_else(|| AppError::Precondition {
            code: "PRICING_SETTINGS_NOT_APPROVED",
            message: "no pricing settings are approved yet: finance proposes them and a \
                      second person approves them"
                .into(),
        })?;
    let settings = pricing_of(&version.value)?;
    Ok((version, settings))
}

/// The version in force (if any) and the proposals under way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingView {
    pub effective: Option<SettingProposal>,
    pub pending: Vec<SettingProposal>,
}

pub async fn get_setting<S: SettingsStore>(
    store: &S,
    principal: &Principal,
    key: SettingKey,
) -> AppResult<SettingView> {
    require_read(principal, key)?;
    let org = principal.organization_id();
    Ok(SettingView {
        effective: store.effective(org, key).await?,
        pending: store.pending(org, key).await?,
    })
}

pub async fn history<S: SettingsStore>(
    store: &S,
    principal: &Principal,
    key: SettingKey,
    before: Option<SettingProposalId>,
    limit: Option<u32>,
) -> AppResult<ProposalPage> {
    require_read(principal, key)?;
    let limit = limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(AppError::field("limit", "must be between 1 and 200"));
    }
    store
        .history(principal.organization_id(), key, before, limit)
        .await
}

/// One proposal of `key`; another key's proposal is not found.
pub async fn get_proposal<S: SettingsStore>(
    store: &S,
    principal: &Principal,
    key: SettingKey,
    id: SettingProposalId,
) -> AppResult<SettingProposal> {
    require_read(principal, key)?;
    store
        .get_proposal(principal.organization_id(), id)
        .await?
        .filter(|p| p.key == key)
        .ok_or(AppError::NotFound("setting proposal"))
}

/// Drafts a change to the pricing setting. Requires `pricing.manage` and a comment.
pub async fn propose_pricing<S: SettingsStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    value: &PricingInput,
    reason: Option<&str>,
) -> AppResult<SettingProposal> {
    let key = SettingKey::Pricing;
    principal.require(permissions(key).0)?;
    let mut errors = Vec::new();
    let settings = PricingSettings::parse("value.", value)
        .map_err(|e| errors.extend(e))
        .ok();
    let reason = comment("comment", reason).map_err(|e| errors.push(e)).ok();
    let (Some(settings), Some(reason)) = (settings, reason) else {
        return Err(errors.into());
    };
    store
        .create_proposal(
            &principal.command(request_id, Some(idempotency)),
            &NewProposal {
                key,
                value: pricing_value(&settings),
                comment: reason,
            },
        )
        .await
}

/// Edits a draft pricing proposal. Requires `pricing.manage`; the editor becomes one of
/// its makers and so never decides it.
pub async fn update_pricing_proposal<S: SettingsStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: SettingProposalId,
    expected_version: i32,
    value: Option<&PricingInput>,
    reason: Option<&str>,
) -> AppResult<SettingProposal> {
    let key = SettingKey::Pricing;
    principal.require(permissions(key).0)?;
    get_proposal(store, principal, key, id).await?;
    let mut errors = Vec::new();
    let value = value.and_then(|v| {
        PricingSettings::parse("value.", v)
            .map_err(|e| errors.extend(e))
            .ok()
            .map(|s| pricing_value(&s))
    });
    let reason = reason.and_then(|r| comment("comment", Some(r)).map_err(|e| errors.push(e)).ok());
    if !errors.is_empty() {
        return Err(errors.into());
    }
    if value.is_none() && reason.is_none() {
        return Err(AppError::field("body", "no changes supplied"));
    }
    store
        .update_proposal(
            &principal.command(request_id, None),
            id,
            expected_version,
            &ProposalChanges {
                value,
                comment: reason,
            },
        )
        .await
}

/// Submits, approves, rejects or withdraws a proposal of `key`. Submit and withdraw need
/// the key's propose permission; approve and reject its approve permission, and a reject a
/// comment.
#[allow(clippy::too_many_arguments)]
pub async fn step_proposal<S: SettingsStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    key: SettingKey,
    id: SettingProposalId,
    action: ProposalAction,
    note: Option<&str>,
) -> AppResult<SettingProposal> {
    let (propose, approve) = permissions(key);
    principal.require(if action.is_decision() {
        approve
    } else {
        propose
    })?;
    get_proposal(store, principal, key, id).await?;
    let note = if action == ProposalAction::Reject {
        Some(comment("comment", note)?)
    } else {
        optional_comment("comment", note)?
    };
    store
        .step_proposal(
            &principal.command(request_id, Some(idempotency)),
            id,
            &ProposalStep {
                action,
                comment: note,
            },
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stored_value_reads_back() {
        let settings = PricingSettings::parse(
            "",
            &PricingInput {
                markup_basis: "markup".into(),
                min_markup_main_to_branch: "2.00".into(),
                min_markup_branch_selling: "10".into(),
                margin_flag_below: "15".into(),
                rounding: "half_up_whole_shilling".into(),
            },
        )
        .unwrap();
        let value = pricing_value(&settings);
        assert_eq!(value["min_markup_main_to_branch"], "2");
        assert_eq!(pricing_of(&value).unwrap(), settings);
        assert!(matches!(
            pricing_of(&json!({"markup_basis": "markup"})),
            Err(AppError::Internal(_))
        ));
    }
}
