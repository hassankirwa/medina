//! Finance's governed settings (plan `finance` phase 3; ADR 0007): the account mapping (A3,
//! `finance_accounts`) and tax codes (A4, `finance_tax`).
//!
//! - Read with `finance.read`, `finance.manage` or `finance.approve`.
//! - Draft, edit, submit and withdraw with `finance.manage`; approve or reject with
//!   `finance.approve`, never by a maker (the shared steps in [`crate::settings`]).
//! - Every account a value names must be on Medina's chart; tax posts to tax accounts only.
//! - Nothing is in force until a person approves a value: [`effective_tax`] says so
//!   (`TAX_SETTINGS_NOT_APPROVED`), and a document uses the rate in force on its own date.

use medina_domain::finance::settings::{
    AccountMapping, AccountMappingInput, TaxSettings, TaxSettingsInput,
};
use medina_domain::settings::{SettingKey, SettingsError, comment};
use medina_domain::shared::ids::{OrganizationId, SettingProposalId};
use serde_json::Value;

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::finance::{AccountRow, FinanceStore};
use crate::ports::settings::{NewProposal, ProposalChanges, SettingProposal, SettingsStore};
use crate::settings::{get_proposal, permissions};

fn stored<T: serde::de::DeserializeOwned>(what: &str, value: &Value) -> AppResult<T> {
    serde_json::from_value(value.clone())
        .map_err(|e| AppError::internal(format!("stored {what} setting does not read: {e}")))
}

fn value_of<T: serde::Serialize>(input: &T) -> AppResult<Value> {
    serde_json::to_value(input).map_err(AppError::internal)
}

/// The account mapping of a stored value; a value that does not read is a bug.
pub fn account_mapping_of(value: &Value) -> AppResult<AccountMapping> {
    let input: AccountMappingInput = stored("finance_accounts", value)?;
    AccountMapping::parse("", &input)
        .map_err(|e| AppError::internal(format!("stored account mapping is invalid: {e:?}")))
}

/// The tax settings of a stored value; a value that does not read is a bug.
pub fn tax_of(value: &Value) -> AppResult<TaxSettings> {
    let input: TaxSettingsInput = stored("finance_tax", value)?;
    TaxSettings::parse("", &input)
        .map_err(|e| AppError::internal(format!("stored tax settings are invalid: {e:?}")))
}

fn on_chart(
    chart: &[AccountRow],
    refs: impl IntoIterator<Item = (String, String)>,
    tax_only: bool,
) -> Vec<SettingsError> {
    refs.into_iter()
        .filter_map(|(field, code)| {
            let message = match chart.iter().find(|a| a.code == code) {
                None => "is not one of Medina's accounts",
                Some(a) if !a.active => "is an inactive account",
                Some(a) if tax_only && a.kind != "tax" => "must be a tax account",
                Some(_) => return None,
            };
            Some(SettingsError {
                field,
                message: message.into(),
            })
        })
        .collect()
}

/// The mapping as checked against the chart, as its stored value.
async fn mapping_value<S: FinanceStore>(
    store: &S,
    org: OrganizationId,
    input: &AccountMappingInput,
    errors: &mut Vec<SettingsError>,
) -> AppResult<Option<Value>> {
    let Ok(mapping) = AccountMapping::parse("value.", input).map_err(|e| errors.extend(e)) else {
        return Ok(None);
    };
    let chart = store.list_accounts(org).await?;
    let refs = input.accounts.iter().enumerate().map(|(i, a)| {
        (
            format!("value.accounts[{i}].account_code"),
            a.account_code.trim().to_owned(),
        )
    });
    let wrong = on_chart(&chart, refs, false);
    if !wrong.is_empty() {
        errors.extend(wrong);
        return Ok(None);
    }
    value_of(&mapping.to_input()).map(Some)
}

/// The tax settings as checked against the chart, as their stored value.
async fn tax_value<S: FinanceStore>(
    store: &S,
    org: OrganizationId,
    input: &TaxSettingsInput,
    errors: &mut Vec<SettingsError>,
) -> AppResult<Option<Value>> {
    let Ok(tax) = TaxSettings::parse("value.", input).map_err(|e| errors.extend(e)) else {
        return Ok(None);
    };
    let chart = store.list_accounts(org).await?;
    let refs = tax
        .accounts()
        .into_iter()
        .map(|(field, code)| (format!("value.{field}"), code.to_owned()));
    let wrong = on_chart(&chart, refs, true);
    if !wrong.is_empty() {
        errors.extend(wrong);
        return Ok(None);
    }
    value_of(&tax.to_input()).map(Some)
}

#[allow(clippy::too_many_arguments)]
async fn propose<S: SettingsStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    key: SettingKey,
    value: Option<Value>,
    reason: Option<&str>,
    mut errors: Vec<SettingsError>,
) -> AppResult<SettingProposal> {
    let reason = comment("comment", reason).map_err(|e| errors.push(e)).ok();
    let (Some(value), Some(reason)) = (value, reason) else {
        return Err(errors.into());
    };
    if !errors.is_empty() {
        return Err(errors.into());
    }
    store
        .create_proposal(
            &principal.command(request_id, Some(idempotency)),
            &NewProposal {
                key,
                value,
                comment: reason,
            },
        )
        .await
}

#[allow(clippy::too_many_arguments)]
async fn update<S: SettingsStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: SettingProposalId,
    expected_version: i32,
    value: Option<Value>,
    reason: Option<&str>,
    mut errors: Vec<SettingsError>,
) -> AppResult<SettingProposal> {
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

/// Drafts a change to the account mapping. Requires `finance.manage` and a comment.
pub async fn propose_accounts<S: SettingsStore + FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &AccountMappingInput,
    reason: Option<&str>,
) -> AppResult<SettingProposal> {
    let key = SettingKey::FinanceAccounts;
    principal.require(permissions(key).0)?;
    let mut errors = Vec::new();
    let value = mapping_value(store, principal.organization_id(), input, &mut errors).await?;
    propose(
        store,
        principal,
        request_id,
        idempotency,
        key,
        value,
        reason,
        errors,
    )
    .await
}

/// Drafts a change to the tax codes. Requires `finance.manage` and a comment.
pub async fn propose_tax<S: SettingsStore + FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &TaxSettingsInput,
    reason: Option<&str>,
) -> AppResult<SettingProposal> {
    let key = SettingKey::FinanceTax;
    principal.require(permissions(key).0)?;
    let mut errors = Vec::new();
    let value = tax_value(store, principal.organization_id(), input, &mut errors).await?;
    propose(
        store,
        principal,
        request_id,
        idempotency,
        key,
        value,
        reason,
        errors,
    )
    .await
}

/// Edits a draft account mapping. Requires `finance.manage`; the editor never decides it.
pub async fn update_accounts<S: SettingsStore + FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: SettingProposalId,
    expected_version: i32,
    input: Option<&AccountMappingInput>,
    reason: Option<&str>,
) -> AppResult<SettingProposal> {
    let key = SettingKey::FinanceAccounts;
    principal.require(permissions(key).0)?;
    get_proposal(store, principal, key, id).await?;
    let mut errors = Vec::new();
    let value = match input {
        Some(i) => mapping_value(store, principal.organization_id(), i, &mut errors).await?,
        None => None,
    };
    update(
        store,
        principal,
        request_id,
        id,
        expected_version,
        value,
        reason,
        errors,
    )
    .await
}

/// Edits a draft tax proposal. Requires `finance.manage`; the editor never decides it.
pub async fn update_tax<S: SettingsStore + FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: SettingProposalId,
    expected_version: i32,
    input: Option<&TaxSettingsInput>,
    reason: Option<&str>,
) -> AppResult<SettingProposal> {
    let key = SettingKey::FinanceTax;
    principal.require(permissions(key).0)?;
    get_proposal(store, principal, key, id).await?;
    let mut errors = Vec::new();
    let value = match input {
        Some(i) => tax_value(store, principal.organization_id(), i, &mut errors).await?,
        None => None,
    };
    update(
        store,
        principal,
        request_id,
        id,
        expected_version,
        value,
        reason,
        errors,
    )
    .await
}

/// The tax settings in force. Anything that taxes a document refuses to run without them.
pub async fn effective_tax<S: SettingsStore>(
    store: &S,
    organization: OrganizationId,
) -> AppResult<(SettingProposal, TaxSettings)> {
    let version = store
        .effective(organization, SettingKey::FinanceTax)
        .await?
        .ok_or_else(|| AppError::Precondition {
            code: "TAX_SETTINGS_NOT_APPROVED",
            message: "no tax codes are approved yet: finance proposes them and the director \
                      approves them"
                .into(),
        })?;
    let tax = tax_of(&version.value)?;
    Ok((version, tax))
}

/// The account mapping in force, if one is approved (the journal export needs it, phase 9).
pub async fn effective_accounts<S: SettingsStore>(
    store: &S,
    organization: OrganizationId,
) -> AppResult<Option<(SettingProposal, AccountMapping)>> {
    match store
        .effective(organization, SettingKey::FinanceAccounts)
        .await?
    {
        Some(v) => {
            let mapping = account_mapping_of(&v.value)?;
            Ok(Some((v, mapping)))
        }
        None => Ok(None),
    }
}
