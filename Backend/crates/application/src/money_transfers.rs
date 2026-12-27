//! Money moved between Medina's own accounts (plan `finance-revision` 7.1.3 and 7.3, F5;
//! ADR 0023): cash taken to the bank, and till money moved to Gulf.
//!
//! - Recorded once. It leaves the first account at once and sits in Money in transit until the
//!   other account's statement shows it. Neither line is ever a customer's payment or a sale.
//! - A branch banks its own cash into its own Gulf account with the deposit slip's number
//!   (`finance.counter` or `finance.till.close` there). Finance (`finance.manage`) records
//!   transfers between till and bank accounts, with any charge.
//! - A statement line carrying the transfer's reference and exact amount is matched by itself;
//!   any other line of the amount is only suggested, since a customer may have paid the same
//!   amount. Finance confirms, undoes a wrong match, or cancels before anything is matched.

use medina_domain::finance::money::Money;
use medina_domain::identity::Permission;
use medina_domain::shared::ids::{BranchId, FinanceJournalId, StatementLineId};
use uuid::Uuid;

use crate::context::IdempotencyKey;
use crate::credit_rules::today_in_nairobi;
use crate::daily_close::{branches_seen, day_of, optional_text, reason_text};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::customer_payments::CustomerPaymentStore;
use crate::ports::money_transfers::{MoneyTransfer, MoneyTransferStore, NewTransfer};
use crate::ports::payment_runs::PaymentJournal;

fn money(field: &'static str, raw: &str) -> AppResult<Money> {
    Money::parse(field, raw).map_err(|e| AppError::field(field, e.to_string()))
}

fn reference_of(raw: Option<&str>) -> AppResult<Option<String>> {
    match optional_text("reference", raw)? {
        Some(t) if t.chars().count() > 100 => {
            Err(AppError::field("reference", "is at most 100 characters"))
        }
        t => Ok(t),
    }
}

/// Records cash taken to the bank from the branch's till into its own Gulf account.
#[allow(clippy::too_many_arguments)]
pub async fn bank_cash<S: MoneyTransferStore + CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    branch: BranchId,
    amount: &str,
    slip: Option<&str>,
    day: Option<&str>,
    note: Option<&str>,
) -> AppResult<MoneyTransfer> {
    principal
        .require_at(Permission::FinanceCounter, branch)
        .or_else(|_| principal.require_at(Permission::FinanceTillClose, branch))?;
    let amount = money("amount", amount)?;
    if amount.is_zero() {
        return Err(AppError::field("amount", "must be above 0.00"));
    }
    let slip = reference_of(slip)?
        .ok_or_else(|| AppError::field("reference", "enter the deposit slip's number"))?;
    let journals = store.money_journals(principal.organization_id()).await?;
    let find = |kind: &str| -> AppResult<FinanceJournalId> {
        journals
            .iter()
            .find(|j| j.active && j.kind == kind && j.branch_id == Some(branch))
            .map(|j| j.id)
            .ok_or_else(|| AppError::Precondition {
                code: "NO_BRANCH_ACCOUNT",
                message: "the branch has no active cash till or Gulf account".into(),
            })
    };
    store
        .record_transfer(
            &principal.command(request_id, Some(key)),
            &NewTransfer {
                id: Uuid::now_v7(),
                kind: "banking",
                branch,
                from_journal: find("cash")?,
                to_journal: find("bank")?,
                amount,
                charge: Money::ZERO,
                sent_on: day_of("day", day, today_in_nairobi())?,
                reference: Some(slip),
                note: optional_text("note", note)?,
            },
        )
        .await
}

/// What finance gives for a transfer between a till and a bank account.
#[derive(Debug, Clone, Default)]
pub struct TransferInput {
    pub amount: String,
    pub charge: Option<String>,
    pub day: Option<String>,
    pub reference: Option<String>,
    pub note: Option<String>,
}

/// Requires `finance.manage`. From a branch's till or bank account to another account of
/// Medina's; cash is banked by its branch.
pub async fn transfer<S: MoneyTransferStore + CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    from: FinanceJournalId,
    to: FinanceJournalId,
    input: &TransferInput,
) -> AppResult<MoneyTransfer> {
    principal.require(Permission::FinanceManage)?;
    let journals = store.money_journals(principal.organization_id()).await?;
    let find = |field: &'static str, id: FinanceJournalId| -> AppResult<&PaymentJournal> {
        journals
            .iter()
            .find(|j| j.id == id && j.active && matches!(j.kind.as_str(), "mpesa" | "bank"))
            .ok_or_else(|| AppError::field(field, "is not an active M-Pesa or bank account"))
    };
    let source = find("from_journal_id", from)?;
    find("to_journal_id", to)?;
    if from == to {
        return Err(AppError::field("to_journal_id", "is the same account"));
    }
    let branch = source.branch_id.ok_or_else(|| {
        AppError::field(
            "from_journal_id",
            "is the closed company-wide account: use a branch's own",
        )
    })?;
    let amount = money("amount", &input.amount)?;
    if amount.is_zero() {
        return Err(AppError::field("amount", "must be above 0.00"));
    }
    let charge = match input
        .charge
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        Some(c) => money("charge", c)?,
        None => Money::ZERO,
    };
    store
        .record_transfer(
            &principal.command(request_id, Some(key)),
            &NewTransfer {
                id: Uuid::now_v7(),
                kind: "transfer",
                branch,
                from_journal: from,
                to_journal: to,
                amount,
                charge,
                sent_on: day_of("day", input.day.as_deref(), today_in_nairobi())?,
                reference: reference_of(input.reference.as_deref())?,
                note: optional_text("note", input.note.as_deref())?,
            },
        )
        .await
}

/// Finance sees every transfer; a branch sees its own.
pub async fn list<S: MoneyTransferStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
    open: bool,
) -> AppResult<Vec<MoneyTransfer>> {
    let seen = branches_seen(principal)?;
    let branches = match (branch, seen) {
        (Some(b), Some(set)) if !set.contains(&b) => {
            return Err(AppError::Forbidden(
                "missing permission finance.counter at the branch".into(),
            ));
        }
        (Some(b), _) => Some(vec![b]),
        (None, set) => set,
    };
    store
        .list_transfers(principal.organization_id(), branches, open, 200)
        .await
}

/// Requires `finance.manage`.
#[allow(clippy::too_many_arguments)]
pub async fn match_line<S: MoneyTransferStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    line: StatementLineId,
    line_version: i32,
) -> AppResult<MoneyTransfer> {
    principal.require(Permission::FinanceManage)?;
    store
        .match_transfer_line(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            line,
            line_version,
        )
        .await
}

/// Requires `finance.manage` and a reason.
#[allow(clippy::too_many_arguments)]
pub async fn unmatch_line<S: MoneyTransferStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    line: StatementLineId,
    reason: Option<&str>,
) -> AppResult<MoneyTransfer> {
    principal.require(Permission::FinanceManage)?;
    let reason = reason_text(reason, "say why the match is wrong")?;
    store
        .unmatch_transfer_line(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            line,
            &reason,
        )
        .await
}

/// Finance cancels any transfer; the head of branch (`finance.till.close`) their own banking.
pub async fn cancel<S: MoneyTransferStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<MoneyTransfer> {
    let found = store
        .get_transfer(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("transfer"))?;
    if principal.require(Permission::FinanceManage).is_err() {
        if let Some(seen) = branches_seen(principal)?
            && !seen.contains(&found.branch_id)
        {
            return Err(AppError::NotFound("transfer"));
        }
        principal.require_at(Permission::FinanceTillClose, found.branch_id)?;
        if found.kind != "banking" {
            return Err(AppError::Forbidden(
                "transfers between accounts are cancelled by finance".into(),
            ));
        }
    }
    let reason = reason_text(reason, "say why it is cancelled")?;
    store
        .cancel_transfer(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &reason,
        )
        .await
}
