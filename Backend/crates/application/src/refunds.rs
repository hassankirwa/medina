//! Refunds to customers (plan `finance-revision` section 8, F6; ADR 0024).
//!
//! - **Ask** (`finance.refund.request` at the branch that received the money): for one payment
//!   (or credit note), the amount, why, and where to send it. Only confirmed money that is not
//!   held for an order or another refund, and never more than was received (VAT withheld was
//!   not). It is set aside from then on. A customer with unpaid invoices is shown first, with
//!   the offer to use the money there; refunding instead needs a reason, and so does sending
//!   it another way than the customer paid.
//! - **Where to**: M-Pesa and bank refunds go only to a number or account saved on the customer
//!   and checked by someone other than who saved it. Cash is handed over at the branch.
//! - **Prepare** (`finance.manage`): the checked account, and the branch account it leaves from.
//! - **Approve** (`finance.approve`): never who asked or prepared; the database refuses it too.
//!   With `cash_refund_limit` set in credit control (default none), the head of branch
//!   (`finance.refund.approve_cash`) approves small cash refunds others asked for; the limit
//!   holds for one customer's in a day.
//! - **Send**: finance with the M-Pesa code or bank reference, or the counter
//!   (`finance.counter`) handing over cash today. Only then is it posted: Dr 1100 Receivables
//!   and any charge, Cr the account, matched to the original payment.
//! - **Statement**: a line carrying the refund's reference and amount is matched by itself; the
//!   same amount alone is suggested.
//! - **Returned**: a refund that failed or came back is reversed with a reason, and the money is
//!   the customer's balance again. The payment itself is never reversed for a refund.

use std::collections::BTreeMap;

use medina_domain::finance::money::Money;
use medina_domain::finance::refund::{RefundMethod, refundable};
use medina_domain::identity::{BranchScope, Permission};
use medina_domain::sales::customers::normalize_phone;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceJournalId, FinanceLineId, StatementLineId,
};
use time::{Date, OffsetDateTime, UtcOffset};
use uuid::Uuid;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::credit_rules::today_in_nairobi;
use crate::daily_close::{day_of, optional_text, reason_text};
use crate::error::{AppError, AppResult};
use crate::finance_settings::effective_credit_control;
use crate::identity::Principal;
use crate::ports::balance_holds::{BalanceHoldStore, OverdueItem};
use crate::ports::customer_payments::CustomerPaymentStore;
use crate::ports::payment_checker::{Confirmation, CreditLine, PaymentCheckerStore};
use crate::ports::refunds::{
    CREATE_SCOPE, NewRefund, NewRefundAccount, Refund, RefundAccount, RefundFilter, RefundStep,
    RefundStore, Sent,
};
use crate::ports::settings::SettingsStore;
use crate::supplier_bills::{fe, text};

fn precondition(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::Precondition {
        code,
        message: message.into(),
    }
}

/// What may be refunded of a credit; `received`: see [`RefundStore::received_left`].
pub fn refundable_of(credit: &CreditLine, received: Option<Money>) -> Money {
    refundable(
        credit.confirmation != Confirmation::Waiting,
        credit.open,
        credit.held,
        received,
    )
}

/// Refuses an amount the credit cannot give back, saying which rule stops it.
pub fn check_source(credit: &CreditLine, received: Option<Money>, amount: Money) -> AppResult<()> {
    if credit.confirmation == Confirmation::Waiting {
        return Err(precondition(
            "NOT_CONFIRMED",
            format!(
                "{} is not confirmed yet: only confirmed money is refunded",
                credit.document
            ),
        ));
    }
    let left = refundable_of(credit, received);
    if amount <= left {
        return Ok(());
    }
    let free = credit.open.checked_sub(credit.held).unwrap_or(Money::ZERO);
    if amount <= credit.open && amount > free {
        return Err(precondition(
            "BALANCE_HELD",
            format!(
                "KES {} of {} is held for an order or another refund: KES {left} can be refunded",
                credit.held, credit.document
            ),
        ));
    }
    Err(precondition(
        "NOT_REFUNDABLE",
        format!("KES {left} of {} can be refunded", credit.document),
    ))
}

/// The branches whose refunds a user sees: finance everywhere; else where they ask, approve
/// or hand over cash.
fn reach(principal: &Principal) -> AppResult<Option<Vec<BranchId>>> {
    if [
        Permission::FinanceRead,
        Permission::FinanceManage,
        Permission::FinanceApprove,
    ]
    .iter()
    .any(|p| principal.require(*p).is_ok())
    {
        return Ok(None);
    }
    principal
        .require_somewhere(Permission::FinanceRefundRequest)
        .or_else(|_| principal.require_somewhere(Permission::FinanceRefundApproveCash))
        .or_else(|_| principal.require_somewhere(Permission::FinanceCounter))?;
    Ok(match principal.access.branch_scope() {
        BranchScope::All => None,
        BranchScope::Only(set) => Some(set.iter().copied().collect()),
    })
}

async fn load<S: RefundStore>(store: &S, principal: &Principal, id: Uuid) -> AppResult<Refund> {
    let within = reach(principal)?;
    store
        .get_refund(principal.organization_id(), id)
        .await?
        .filter(|r| within.as_ref().is_none_or(|b| b.contains(&r.branch_id)))
        .ok_or(AppError::NotFound("refund"))
}

async fn cash_limit<S: SettingsStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Option<Money>> {
    Ok(effective_credit_control(store, principal.organization_id())
        .await?
        .and_then(|c| c.cash_refund_limit))
}

/// A credit of the customer's and what can be refunded of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundSource {
    pub credit: CreditLine,
    pub refundable: Money,
    /// The way the customer paid.
    pub preferred: Option<RefundMethod>,
    /// The caller may ask for it (it was received at a branch of theirs).
    pub may_request: bool,
}

/// What the screen needs to ask for a refund.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundOptions {
    pub sources: Vec<RefundSource>,
    /// Unpaid invoices the money could go on instead, oldest first.
    pub unpaid: Vec<OverdueItem>,
    pub accounts: Vec<RefundAccount>,
    /// Up to this, the head of branch approves cash refunds.
    pub cash_limit: Option<Money>,
}

pub async fn options<S>(
    store: &S,
    principal: &Principal,
    customer: CustomerId,
) -> AppResult<RefundOptions>
where
    S: RefundStore + PaymentCheckerStore + BalanceHoldStore + SettingsStore,
{
    reach(principal)?;
    let org = principal.organization_id();
    let money = store.customer_money(org, customer).await?;
    let received: BTreeMap<FinanceLineId, Money> = store
        .received_left(org, customer)
        .await?
        .into_iter()
        .collect();
    Ok(RefundOptions {
        sources: money
            .credits
            .into_iter()
            .map(|c| RefundSource {
                refundable: refundable_of(&c, received.get(&c.line_id).copied()),
                preferred: RefundMethod::preferred(c.method.as_deref()),
                may_request: c.branch_id.is_some_and(|b| {
                    principal
                        .require_at(Permission::FinanceRefundRequest, b)
                        .is_ok()
                }),
                credit: c,
            })
            .collect(),
        unpaid: store.overdue_items(org, customer, None).await?,
        accounts: store.refund_accounts(org, customer).await?,
        cash_limit: cash_limit(store, principal).await?,
    })
}

/// A refund as asked for.
#[derive(Debug, Clone, Default)]
pub struct RefundInput {
    pub customer: Option<CustomerId>,
    pub source_line: Option<FinanceLineId>,
    pub amount: Option<String>,
    pub method: Option<RefundMethod>,
    pub account: Option<Uuid>,
    pub reason: Option<String>,
    pub method_reason: Option<String>,
    pub unpaid_reason: Option<String>,
}

/// The customer's account a refund is sent to: theirs, of the refund's kind and in use.
fn check_account(
    accounts: &[RefundAccount],
    id: Option<Uuid>,
    method: RefundMethod,
) -> AppResult<Option<&RefundAccount>> {
    let field = |m: &str| AppError::field("refund_account_id", m);
    match (method, id) {
        (RefundMethod::Cash, None) => Ok(None),
        (RefundMethod::Cash, Some(_)) => Err(field("cash is handed over at the branch")),
        (_, None) => Err(field("choose the customer's number or account")),
        (_, Some(id)) => {
            let a = accounts
                .iter()
                .find(|a| a.id == id && a.kind == method)
                .ok_or_else(|| field("is not a saved account of this customer and kind"))?;
            if a.retired_at.is_some() {
                return Err(field("is no longer used: choose another"));
            }
            Ok(Some(a))
        }
    }
}

/// Asks for a refund; its money is set aside from now on.
pub async fn request<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    input: RefundInput,
) -> AppResult<Refund>
where
    S: RefundStore + PaymentCheckerStore + BalanceHoldStore + SettingsStore,
{
    principal.require_somewhere(Permission::FinanceRefundRequest)?;
    let meta = principal.command(request_id, Some(key));
    if let Some(done) = store.replayed_refund(&meta, CREATE_SCOPE).await? {
        return Ok(done);
    }
    let org = principal.organization_id();
    let mut errors = Vec::new();
    if input.customer.is_none() {
        errors.push(fe("customer_id", "is required"));
    }
    if input.source_line.is_none() {
        errors.push(fe("source_line_id", "choose the payment to refund"));
    }
    if input.method.is_none() {
        errors.push(fe("method", "is mpesa, bank or cash"));
    }
    let amount = match Money::parse("amount", input.amount.as_deref().unwrap_or("").trim()) {
        Ok(m) if !m.is_zero() => Some(m),
        Ok(_) => {
            errors.push(fe("amount", "must be more than zero"));
            None
        }
        Err(e) => {
            errors.push(fe("amount", e.to_string()));
            None
        }
    };
    let reason = text(&mut errors, "reason", input.reason.as_deref(), 500, true);
    let mut method_reason = text(
        &mut errors,
        "method_reason",
        input.method_reason.as_deref(),
        500,
        false,
    );
    let mut unpaid_reason = text(
        &mut errors,
        "unpaid_reason",
        input.unpaid_reason.as_deref(),
        500,
        false,
    );
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let (Some(customer), Some(source_line), Some(method), Some(amount), Some(reason)) = (
        input.customer,
        input.source_line,
        input.method,
        amount,
        reason,
    ) else {
        return Err(AppError::internal("checked refund missing a field"));
    };
    let money = store.customer_money(org, customer).await?;
    let credit = money
        .credits
        .iter()
        .find(|c| c.line_id == source_line)
        .ok_or_else(|| {
            AppError::field("source_line_id", "has no money left on account to refund")
        })?;
    let branch = credit
        .branch_id
        .ok_or_else(|| AppError::internal("credit without a branch"))?;
    principal.require_at(Permission::FinanceRefundRequest, branch)?;
    let received = store
        .received_left(org, customer)
        .await?
        .into_iter()
        .find(|(l, _)| *l == source_line)
        .map(|(_, m)| m);
    check_source(credit, received, amount)?;
    let accounts = store.refund_accounts(org, customer).await?;
    check_account(&accounts, input.account, method)?;
    let another_way =
        RefundMethod::preferred(credit.method.as_deref()).is_some_and(|p| p != method);
    if !another_way {
        method_reason = None;
    } else if method_reason.is_none() {
        errors.push(fe(
            "method_reason",
            "the customer paid another way: say why it is not sent back that way",
        ));
    }
    if store.overdue_items(org, customer, None).await?.is_empty() {
        unpaid_reason = None;
    } else if unpaid_reason.is_none() {
        errors.push(fe(
            "unpaid_reason",
            "the customer has unpaid invoices: use the money there, or say why it is refunded",
        ));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let small_cash = method == RefundMethod::Cash
        && cash_limit(store, principal)
            .await?
            .is_some_and(|l| amount <= l);
    store
        .create_refund(
            &meta,
            &NewRefund {
                id: Uuid::now_v7(),
                customer,
                source_line,
                amount,
                method,
                account: input.account,
                reason,
                method_reason,
                unpaid_reason,
                small_cash,
            },
        )
        .await
}

/// The branch account a refund leaves from: the one named, else the branch's own of the
/// refund's kind.
async fn journal_of<S: CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    refund: &Refund,
    chosen: Option<FinanceJournalId>,
) -> AppResult<FinanceJournalId> {
    let journals = store.money_journals(principal.organization_id()).await?;
    let mut fits = journals.iter().filter(|j| {
        j.active
            && j.account_id.is_some()
            && j.branch_id == Some(refund.branch_id)
            && refund.method.leaves_from(&j.kind)
    });
    match chosen {
        Some(id) => fits.find(|j| j.id == id).map(|j| j.id).ok_or_else(|| {
            AppError::field(
                "journal_id",
                format!(
                    "is not an account of {} it can leave from",
                    refund.branch_name
                ),
            )
        }),
        None => fits
            .find(|j| j.kind == refund.method.as_str())
            .map(|j| j.id)
            .ok_or_else(|| {
                precondition(
                    "NO_BRANCH_ACCOUNT",
                    format!(
                        "{} has no active account to send this from",
                        refund.branch_name
                    ),
                )
            }),
    }
}

/// Finance prepares it: the checked destination and the account it leaves from.
#[allow(clippy::too_many_arguments)]
pub async fn prepare<S: RefundStore + CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    account: Option<Uuid>,
    journal: Option<FinanceJournalId>,
    note: Option<&str>,
) -> AppResult<Refund> {
    principal.require(Permission::FinanceManage)?;
    let refund = load(store, principal, id).await?;
    let note = optional_text("note", note)?;
    let accounts = store
        .refund_accounts(principal.organization_id(), refund.customer_id)
        .await?;
    let account = account.or(refund.account.as_ref().map(|a| a.id));
    let chosen = check_account(&accounts, account, refund.method)?;
    if chosen.is_some_and(|a| a.checked_at.is_none()) {
        return Err(precondition(
            "ACCOUNT_NOT_CHECKED",
            "nobody has checked this number or account yet: someone other than who saved it \
             confirms it with the customer first",
        ));
    }
    let journal = journal_of(store, principal, &refund, journal).await?;
    store
        .step_refund(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &RefundStep::Prepare {
                account,
                journal,
                note,
            },
        )
        .await
}

/// The director approves a prepared refund; the head of branch a small cash one. Never who
/// asked or prepared.
pub async fn approve<S: RefundStore + CustomerPaymentStore + SettingsStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    note: Option<&str>,
) -> AppResult<Refund> {
    let refund = load(store, principal, id).await?;
    let small = refund.small_cash && refund.prepared_by.is_none();
    if small {
        principal.require_at(Permission::FinanceRefundApproveCash, refund.branch_id)?;
    } else {
        principal.require(Permission::FinanceApprove)?;
    }
    if principal.user_id == refund.requested_by || Some(principal.user_id) == refund.prepared_by {
        return Err(AppError::SelfApproval);
    }
    let note = optional_text("note", note)?;
    let step = if small {
        let limit = cash_limit(store, principal)
            .await?
            .filter(|l| refund.amount <= *l)
            .ok_or_else(|| {
                precondition(
                    "OVER_CASH_LIMIT",
                    "the limit for cash refunds at the branch is lower now: finance prepares it \
                     and the director approves",
                )
            })?;
        RefundStep::ApproveCash {
            journal: journal_of(store, principal, &refund, None).await?,
            limit,
            note,
        }
    } else {
        RefundStep::Approve { note }
    };
    store
        .step_refund(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &step,
        )
        .await
}

/// Refuses it with a reason, before it is sent: finance, the director, or the head of branch
/// for a small cash refund they could have approved. The money is available again.
pub async fn reject<S: RefundStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<Refund> {
    let refund = load(store, principal, id).await?;
    principal
        .require(Permission::FinanceManage)
        .or_else(|_| principal.require(Permission::FinanceApprove))
        .or_else(|e| {
            if refund.small_cash && refund.prepared_by.is_none() {
                principal.require_at(Permission::FinanceRefundApproveCash, refund.branch_id)
            } else {
                Err(e)
            }
        })?;
    let reason = reason_text(reason, "say why it is refused")?;
    store
        .step_refund(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &RefundStep::Reject { reason },
        )
        .await
}

/// Who asked takes it back, before it is sent.
pub async fn withdraw<S: RefundStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<Refund> {
    let refund = load(store, principal, id).await?;
    if refund.requested_by != principal.user_id {
        return Err(AppError::Forbidden(
            "only who asked for a refund withdraws it".into(),
        ));
    }
    let reason = reason_text(reason, "say why it is no longer needed")?;
    store
        .step_refund(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &RefundStep::Withdraw { reason },
        )
        .await
}

/// How the money left.
#[derive(Debug, Clone, Default)]
pub struct SentInput {
    pub reference: Option<String>,
    pub day: Option<String>,
    pub charge: Option<String>,
    pub received_by: Option<String>,
}

fn nairobi_day(at: OffsetDateTime) -> Date {
    at.to_offset(UtcOffset::from_hms(3, 0, 0).unwrap_or(UtcOffset::UTC))
        .date()
}

/// Records that an approved refund was sent, or cash handed over, and posts it.
pub async fn pay<S: RefundStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    input: &SentInput,
) -> AppResult<Refund> {
    let refund = load(store, principal, id).await?;
    let cash = refund.method == RefundMethod::Cash;
    if cash {
        principal.require_at(Permission::FinanceCounter, refund.branch_id)?;
    } else {
        principal.require(Permission::FinanceManage)?;
    }
    let today = today_in_nairobi();
    let on = day_of("day", input.day.as_deref(), today)?;
    let mut errors = Vec::new();
    let reference = text(
        &mut errors,
        "reference",
        input.reference.as_deref(),
        100,
        !cash,
    );
    let received_by = text(
        &mut errors,
        "received_by",
        input.received_by.as_deref(),
        200,
        cash,
    );
    let charge = match input
        .charge
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        None => Money::ZERO,
        Some(c) => Money::parse("charge", c).unwrap_or_else(|e| {
            errors.push(fe("charge", e.to_string()));
            Money::ZERO
        }),
    };
    if cash {
        if reference.is_some() {
            errors.push(fe("reference", "cash has no reference"));
        }
        if !charge.is_zero() {
            errors.push(fe("charge", "cash has no charge"));
        }
        if on != today {
            errors.push(fe("day", "cash is handed over and recorded the same day"));
        }
    } else if received_by.is_some() {
        errors.push(fe("received_by", "is for cash only"));
    }
    if refund.approved_at.is_some_and(|at| on < nairobi_day(at)) {
        errors.push(fe("day", "is before the refund was approved"));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    store
        .step_refund(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &RefundStep::Pay(Sent {
                on,
                reference,
                received_by,
                charge,
            }),
        )
        .await
}

/// Records that a sent refund failed or came back: its entry is reversed and the money is the
/// customer's balance again. Requires `finance.manage` and a reason.
#[allow(clippy::too_many_arguments)]
pub async fn give_back<S: RefundStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    day: Option<&str>,
    reason: Option<&str>,
) -> AppResult<Refund> {
    principal.require(Permission::FinanceManage)?;
    let refund = load(store, principal, id).await?;
    let reason = reason_text(reason, "say why the money came back")?;
    let on = day_of("day", day, today_in_nairobi())?;
    if refund.paid_on.is_some_and(|p| on < p) {
        return Err(AppError::field("day", "is before it was sent"));
    }
    if refund.method == RefundMethod::Cash && on != today_in_nairobi() {
        return Err(AppError::field(
            "day",
            "cash is put back in the till and recorded the same day",
        ));
    }
    store
        .step_refund(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &RefundStep::Return { on, reason },
        )
        .await
}

/// Confirms the statement line that shows it leaving. Requires `finance.manage`.
#[allow(clippy::too_many_arguments)]
pub async fn match_line<S: RefundStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    line: StatementLineId,
    line_version: i32,
) -> AppResult<Refund> {
    principal.require(Permission::FinanceManage)?;
    store
        .match_refund_line(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            line,
            line_version,
        )
        .await
}

/// Undoes a wrong statement match. Requires `finance.manage` and a reason.
pub async fn unmatch_line<S: RefundStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<Refund> {
    principal.require(Permission::FinanceManage)?;
    let reason = reason_text(reason, "say why the match is wrong")?;
    store
        .unmatch_refund_line(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &reason,
        )
        .await
}

pub async fn get<S: RefundStore>(store: &S, principal: &Principal, id: Uuid) -> AppResult<Refund> {
    load(store, principal, id).await
}

pub async fn list<S: RefundStore>(
    store: &S,
    principal: &Principal,
    mut filter: RefundFilter,
    page: Page,
) -> AppResult<Paged<Refund>> {
    filter.branches = reach(principal)?;
    store
        .list_refunds(principal.organization_id(), &filter, page)
        .await
}

pub async fn accounts<S: RefundStore>(
    store: &S,
    principal: &Principal,
    customer: CustomerId,
) -> AppResult<Vec<RefundAccount>> {
    reach(principal)?;
    store
        .refund_accounts(principal.organization_id(), customer)
        .await
}

/// A number or account as typed.
#[derive(Debug, Clone, Default)]
pub struct AccountInput {
    pub kind: Option<RefundMethod>,
    pub number: String,
    pub bank_name: Option<String>,
    pub holder_name: String,
}

/// Saves a number or account of the customer's. It is used once someone else checked it.
pub async fn add_account<S: RefundStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    customer: CustomerId,
    input: &AccountInput,
) -> AppResult<RefundAccount> {
    principal.require_somewhere(Permission::FinanceRefundRequest)?;
    let mut errors = Vec::new();
    let kind = input.kind.filter(|k| *k != RefundMethod::Cash);
    if kind.is_none() {
        errors.push(fe("kind", "is mpesa or bank"));
    }
    let holder_name = text(
        &mut errors,
        "holder_name",
        Some(&input.holder_name),
        200,
        true,
    );
    let bank_name = text(
        &mut errors,
        "bank_name",
        input.bank_name.as_deref(),
        100,
        kind == Some(RefundMethod::Bank),
    );
    if kind == Some(RefundMethod::Mpesa) && bank_name.is_some() {
        errors.push(fe("bank_name", "is for bank accounts only"));
    }
    let number = match kind {
        Some(RefundMethod::Mpesa) => match normalize_phone(&input.number) {
            Ok(n) => Some(n),
            Err(e) => {
                errors.push(fe("number", e.message));
                None
            }
        },
        _ => text(&mut errors, "number", Some(&input.number), 50, true),
    };
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let (Some(kind), Some(number), Some(holder_name)) = (kind, number, holder_name) else {
        return Err(AppError::internal("checked refund account missing a field"));
    };
    store
        .add_refund_account(
            &principal.command(request_id, Some(key)),
            &NewRefundAccount {
                id: Uuid::now_v7(),
                customer,
                kind,
                number,
                bank_name,
                holder_name,
            },
        )
        .await
}

/// Confirms a saved number or account with the customer, saying how. Finance or the director,
/// never who saved it.
pub async fn check_account_with_customer<S: RefundStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    note: Option<&str>,
) -> AppResult<RefundAccount> {
    principal
        .require(Permission::FinanceManage)
        .or_else(|_| principal.require(Permission::FinanceApprove))?;
    let account = store
        .get_refund_account(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("refund account"))?;
    if account.added_by == principal.user_id {
        return Err(AppError::SelfApproval);
    }
    let note = optional_text("note", note)?
        .ok_or_else(|| AppError::field("note", "say how it was checked with the customer"))?;
    store
        .check_refund_account(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &note,
        )
        .await
}

/// Stops using a number or account: finance, or who saved it.
pub async fn retire_account<S: RefundStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<RefundAccount> {
    let account = store
        .get_refund_account(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("refund account"))?;
    if account.added_by != principal.user_id {
        principal.require(Permission::FinanceManage)?;
    }
    let reason = reason_text(reason, "say why it is no longer used")?;
    store
        .retire_refund_account(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &reason,
        )
        .await
}
