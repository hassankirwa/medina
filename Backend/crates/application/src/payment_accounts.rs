//! Branch payment accounts (plan `finance-revision` F1, sections 5.3 and 5.4).
//!
//! - The governed setting `branch_payment_accounts`: each branch's M-Pesa till and Gulf account
//!   number. Read with `finance.read`, `finance.manage` or `finance.approve`; drafted with
//!   `finance.manage`; approved by someone else with `finance.approve` (a wrong number sends
//!   customers' money to a stranger). Each account must name a branch of the organization.
//! - Counter staff see their own branch's accounts only ([`branch_accounts`]).
//! - A customer payment by M-Pesa or bank goes to the branch's own account only: never the
//!   company-wide one, never another branch's ([`account_for`]).

use medina_domain::finance::payment_accounts::{
    PaymentAccount, PaymentAccountKind, PaymentAccounts, PaymentAccountsInput, sample,
};
use medina_domain::identity::Permission;
use medina_domain::settings::{SettingKey, SettingsError};
use medina_domain::shared::ids::{BranchId, OrganizationId, SettingProposalId};
use serde_json::Value;
use time::Date;

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult};
use crate::finance_settings::{propose, stored, update, value_of};
use crate::identity::Principal;
use crate::opening_invoices::today;
use crate::ports::settings::{SettingProposal, SettingsStore};
use crate::ports::store::OrganizationStore;
use crate::settings::{get_proposal, permissions};

const KEY: SettingKey = SettingKey::BranchPaymentAccounts;

/// The accounts of a stored value; a value that does not read is a bug.
pub fn payment_accounts_of(value: &Value) -> AppResult<PaymentAccounts> {
    let input: PaymentAccountsInput = stored("branch_payment_accounts", value)?;
    PaymentAccounts::parse("", &input)
        .map_err(|e| AppError::internal(format!("stored payment accounts are invalid: {e:?}")))
}

async fn accounts_value<S: OrganizationStore>(
    store: &S,
    org: OrganizationId,
    input: &PaymentAccountsInput,
    errors: &mut Vec<SettingsError>,
) -> AppResult<Option<Value>> {
    let Ok(accounts) = PaymentAccounts::parse("value.", input).map_err(|e| errors.extend(e)) else {
        return Ok(None);
    };
    let branches = store.list_branches(org).await?;
    for (i, a) in accounts.accounts.iter().enumerate() {
        if !branches.iter().any(|b| b.id.as_uuid() == a.branch_id) {
            errors.push(SettingsError {
                field: format!("value.accounts[{i}].branch_id"),
                message: "is not a branch of the organization".into(),
            });
        }
    }
    if !errors.is_empty() {
        return Ok(None);
    }
    value_of(&accounts.to_input()).map(Some)
}

/// Drafts a change to the branch payment accounts. Requires `finance.manage` and a comment;
/// someone else with `finance.approve` decides it.
pub async fn propose_payment_accounts<S: SettingsStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &PaymentAccountsInput,
    reason: Option<&str>,
) -> AppResult<SettingProposal> {
    principal.require(permissions(KEY).0)?;
    let mut errors = Vec::new();
    let value = accounts_value(store, principal.organization_id(), input, &mut errors).await?;
    propose(
        store,
        principal,
        request_id,
        idempotency,
        KEY,
        value,
        reason,
        errors,
    )
    .await
}

/// Edits a draft. Requires `finance.manage`.
#[allow(clippy::too_many_arguments)]
pub async fn update_payment_accounts<S: SettingsStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: SettingProposalId,
    expected_version: i32,
    input: Option<&PaymentAccountsInput>,
    reason: Option<&str>,
) -> AppResult<SettingProposal> {
    principal.require(permissions(KEY).0)?;
    get_proposal(store, principal, KEY, id).await?;
    let mut errors = Vec::new();
    let value = match input {
        Some(i) => accounts_value(store, principal.organization_id(), i, &mut errors).await?,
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

/// The accounts in force: empty until someone approves a value (no branch then takes M-Pesa
/// or bank payments).
pub async fn effective_payment_accounts<S: SettingsStore>(
    store: &S,
    organization: OrganizationId,
) -> AppResult<PaymentAccounts> {
    match store.effective(organization, KEY).await? {
        Some(v) => payment_accounts_of(&v.value),
        None => Ok(PaymentAccounts::default()),
    }
}

/// A first proposal for the organization's active branches, from today: demo numbers except
/// Nairobi's Gulf account, which the owner confirmed.
pub async fn sample_payment_accounts<S: OrganizationStore>(
    store: &S,
    organization: OrganizationId,
) -> AppResult<PaymentAccountsInput> {
    let branches: Vec<_> = store
        .list_branches(organization)
        .await?
        .into_iter()
        .filter(|b| b.active)
        .map(|b| (b.id.as_uuid(), b.code, b.name))
        .collect();
    Ok(sample(&branches, today()))
}

/// A branch's accounts, as staff at its counter see them. Requires `finance.counter` at the
/// branch, or `finance.read`, `finance.manage` or `finance.approve`.
pub async fn branch_accounts<S: SettingsStore>(
    store: &S,
    principal: &Principal,
    branch: BranchId,
) -> AppResult<Vec<PaymentAccount>> {
    let finance = [
        Permission::FinanceRead,
        Permission::FinanceManage,
        Permission::FinanceApprove,
    ]
    .into_iter()
    .any(|p| principal.access.has(p));
    if !finance {
        principal.require_at(Permission::FinanceCounter, branch)?;
    }
    let accounts = effective_payment_accounts(store, principal.organization_id()).await?;
    Ok(accounts.of_branch(branch.as_uuid()).cloned().collect())
}

/// The branch's own account that takes a payment of this journal kind on `on`, or a refusal
/// naming what is missing. `None` for cash, which needs no number. Never another branch's.
pub fn account_for<'a>(
    accounts: &'a PaymentAccounts,
    branch: BranchId,
    branch_name: &str,
    journal_kind: &str,
    on: Date,
) -> AppResult<Option<&'a PaymentAccount>> {
    let Some(kind) = PaymentAccountKind::for_journal_kind(journal_kind) else {
        return Ok(None);
    };
    accounts
        .taking(branch.as_uuid(), kind, on)
        .map(Some)
        .ok_or_else(|| AppError::Precondition {
            code: "PAYMENT_ACCOUNTS",
            message: format!(
                "{branch_name} has no approved {} taking payments on {on}: finance adds it in \
                 Settings, Branch payment accounts",
                kind.label()
            ),
        })
}
