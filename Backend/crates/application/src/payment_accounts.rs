//! Branch payment accounts (plan `finance-revision` F1, sections 5.3 and 5.4; owner, 24 Dec
//! 2026: set per branch by its head or manager).
//!
//! - Every selling branch starts with a dummy Safaricom till and a dummy Gulf account
//!   (`DEMO-…`); Nairobi's Gulf account is the owner's real `0900364801` (migration).
//! - The branch's head or manager (`finance.payment_accounts.manage` at the branch) changes the
//!   label, number, start date or closes it, with a reason. Every change is kept.
//! - Finance (`finance.read`, `.manage`, `.approve`) reads every branch's; counter staff their
//!   own branch's ([`branch_accounts`]).
//! - A customer payment by M-Pesa or bank goes to the branch's own account only: never the
//!   company-wide one, never another branch's ([`account_for`]).

use medina_domain::finance::payment_accounts::{
    PaymentAccount, PaymentAccountInput, PaymentAccountKind, PaymentAccounts, PaymentAccountsInput,
};
use medina_domain::identity::Permission;
use medina_domain::settings::comment;
use medina_domain::shared::ids::{BranchId, OrganizationId};
use time::Date;

use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::payment_accounts::{
    AccountChange, AccountHistoryEntry, BranchAccountRecord, PaymentAccountStore,
};

/// The accounts payments use: every branch's, as stored.
pub async fn effective_payment_accounts<S: PaymentAccountStore>(
    store: &S,
    organization: OrganizationId,
) -> AppResult<PaymentAccounts> {
    store.payment_accounts(organization).await
}

fn reads_all(principal: &Principal) -> bool {
    [
        Permission::FinanceRead,
        Permission::FinanceManage,
        Permission::FinanceApprove,
    ]
    .into_iter()
    .any(|p| principal.access.has(p))
}

fn manages(principal: &Principal, branch: BranchId) -> bool {
    principal
        .require_at(Permission::FinancePaymentAccountsManage, branch)
        .is_ok()
}

/// A branch's accounts, as staff at its counter see them. Requires `finance.counter` or
/// `finance.payment_accounts.manage` at the branch, or `finance.read`, `.manage` or `.approve`.
pub async fn branch_accounts<S: PaymentAccountStore>(
    store: &S,
    principal: &Principal,
    branch: BranchId,
) -> AppResult<Vec<PaymentAccount>> {
    if !reads_all(principal) && !manages(principal, branch) {
        principal.require_at(Permission::FinanceCounter, branch)?;
    }
    let accounts = store.payment_accounts(principal.organization_id()).await?;
    Ok(accounts.of_branch(branch.as_uuid()).cloned().collect())
}

/// The accounts the caller may see in Settings: finance sees every branch's, a head or
/// manager the branches they manage. `editable` says which they may change.
pub async fn list_for_settings<S: PaymentAccountStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<(BranchAccountRecord, bool)>> {
    let all = reads_all(principal);
    if !all {
        principal.require_somewhere(Permission::FinancePaymentAccountsManage)?;
    }
    Ok(store
        .branch_account_records(principal.organization_id())
        .await?
        .into_iter()
        .filter_map(|r| {
            let branch = BranchId::from_uuid(r.account.branch_id);
            let editable = manages(principal, branch);
            (all || editable).then_some((r, editable))
        })
        .collect())
}

/// What a head or manager changes; `None` keeps the field.
#[derive(Debug, Clone, Default)]
pub struct AccountEdit {
    pub label: Option<String>,
    pub number: Option<String>,
    pub active: Option<bool>,
    pub start_date: Option<String>,
    /// The version the editor saw; a stale one is refused.
    pub expected_version: i32,
    /// Why the account changed; required.
    pub reason: Option<String>,
}

/// Changes one of a branch's accounts. Requires `finance.payment_accounts.manage` at the
/// branch, `expected_version` and a reason. The number is checked like any (5-7 digit till,
/// 6-20 digit bank account, or a DEMO value) and must not be another branch's.
pub async fn update_branch_account<S: PaymentAccountStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    branch: BranchId,
    kind: PaymentAccountKind,
    edit: &AccountEdit,
) -> AppResult<BranchAccountRecord> {
    let expected_version = edit.expected_version;
    principal.require_at(Permission::FinancePaymentAccountsManage, branch)?;
    let current = store
        .branch_account_records(principal.organization_id())
        .await?
        .into_iter()
        .find(|r| r.account.branch_id == branch.as_uuid() && r.account.kind == kind)
        .ok_or(AppError::NotFound("payment account"))?;
    let mut errors = Vec::new();
    let reason = comment("reason", edit.reason.as_deref())
        .map_err(|e| {
            errors.push(FieldError {
                field: e.field,
                message: e.message,
            })
        })
        .ok();
    let old = &current.account;
    let text_date = |d: Date| format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day());
    let input = PaymentAccountInput {
        branch_id: old.branch_id,
        kind: kind.as_str().into(),
        label: edit.label.clone().unwrap_or_else(|| old.label.clone()),
        number: edit
            .number
            .as_deref()
            .map(|n| n.trim().to_ascii_uppercase())
            .unwrap_or_else(|| old.number.clone()),
        paybill: old.paybill.clone(),
        active: edit.active.unwrap_or(old.active),
        start_date: edit
            .start_date
            .clone()
            .unwrap_or_else(|| text_date(old.start_date)),
    };
    let parsed = PaymentAccounts::parse(
        "",
        &PaymentAccountsInput {
            accounts: vec![input],
        },
    )
    .map_err(|e| {
        errors.extend(e.into_iter().map(|e| FieldError {
            field: e.field.trim_start_matches("accounts[0].").to_owned(),
            message: e.message,
        }))
    })
    .ok()
    .and_then(|p| p.accounts.into_iter().next());
    let (Some(new), Some(reason)) = (parsed, reason) else {
        return Err(AppError::Validation(errors));
    };
    let mut changes = Vec::new();
    let mut note = |field: &'static str, a: String, b: String| {
        if a != b {
            changes.push(AccountChange {
                field,
                old_value: Some(a),
                new_value: Some(b),
            });
        }
    };
    note("label", old.label.clone(), new.label.clone());
    note("number", old.number.clone(), new.number.clone());
    note("active", old.active.to_string(), new.active.to_string());
    note(
        "start_date",
        text_date(old.start_date),
        text_date(new.start_date),
    );
    if changes.is_empty() {
        return Err(AppError::field("number", "nothing changed"));
    }
    let meta = principal.command(request_id, None);
    store
        .update_branch_account(&meta, &new, expected_version, &changes, &reason)
        .await
}

/// Changes newest first: finance sees every branch's, a head or manager their branches'.
pub async fn history<S: PaymentAccountStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
    limit: i64,
) -> AppResult<Vec<AccountHistoryEntry>> {
    let all = reads_all(principal);
    if let Some(b) = branch
        && !all
        && !manages(principal, b)
    {
        principal.require_at(Permission::FinancePaymentAccountsManage, b)?;
    }
    if !all && branch.is_none() {
        principal.require_somewhere(Permission::FinancePaymentAccountsManage)?;
    }
    let found = store
        .branch_account_history(principal.organization_id(), branch, limit.clamp(1, 200))
        .await?;
    Ok(found
        .into_iter()
        .filter(|h| all || manages(principal, h.branch_id))
        .collect())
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
                "{branch_name} has no open {} taking payments on {on}: the branch's head or \
                 manager sets it in Settings, Branch payments",
                kind.label()
            ),
        })
}
