//! Take payment (plan `finance-revision` section 6, F4; ADR 0021).
//!
//! One screen pays one order: the customer's balance, M-Pesa payments by the codes the
//! customer reads out, and cash, in one step that saves everything or nothing and gives one
//! receipt. The rules of the split are in `medina_domain::finance::take_payment`.
//!
//! - Who: `finance.counter` at the order's branch; an M-Pesa line also needs
//!   `customers.payment.confirm` there, a balance line `customers.balance.use`.
//! - The balance used is the customer's confirmed money received at the selling branch.
//!   With overdue invoices it is refused here: Balance on the order screen asks for the
//!   override (F3).
//! - An M-Pesa code is checked like the seller's check (F2): an unknown or used code counts
//!   as a wrong code and refuses the whole step. Money paid to another branch's account is
//!   confirmed there first.
//! - Undo needs a reason and is refused once goods were handed over or delivered.

use medina_domain::finance::money::Money;
use medina_domain::finance::payment_checker::{MAX_WRONG_CODES, code_from_input};
use medina_domain::finance::take_payment::{TakeError, split};
use medina_domain::identity::Permission;
use medina_domain::shared::ids::SalesOrderId;
use uuid::Uuid;

use crate::context::IdempotencyKey;
use crate::customer_payments::{PaymentInput, prepare_payment};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::balance_holds::BalanceHoldStore;
use crate::ports::customer_payments::CustomerPaymentStore;
use crate::ports::finance::FinanceStore;
use crate::ports::payment_accounts::PaymentAccountStore;
use crate::ports::payment_checker::{CodeCheck, PaymentCheckerStore, ReceiptStatus};
use crate::ports::store::OrganizationStore;
use crate::ports::take_payment::{PaymentTaking, TakeCash, TakeMpesa, TakePaymentStore, TakePlan};
use crate::supplier_bills::fe;

/// At most this many M-Pesa codes in one step.
pub const MAX_MPESA: usize = 5;

/// A step as typed.
#[derive(Debug, Clone, Default)]
pub struct TakeInput {
    /// From the customer's balance.
    pub balance: Option<String>,
    /// The codes (or whole messages) the customer reads out.
    pub mpesa_codes: Vec<String>,
    /// Cash handed over.
    pub cash: Option<String>,
    /// Leave the change on the customer's account instead of giving it back.
    pub keep_change: bool,
}

fn amount(errors: &mut Vec<FieldError>, field: &'static str, raw: Option<&str>) -> Money {
    match raw.map(str::trim).filter(|t| !t.is_empty()) {
        None => Money::ZERO,
        Some(t) => Money::parse(field, t).unwrap_or_else(|e| {
            errors.push(fe(field, e.to_string()));
            Money::ZERO
        }),
    }
}

fn refused(e: TakeError) -> AppError {
    let code = match e {
        TakeError::NothingDue => "ORDER_PAID",
        TakeError::Short { .. } => "NOT_ENOUGH",
        TakeError::BalanceTooLarge { .. } => {
            return AppError::field("balance", e.to_string());
        }
        TakeError::CashNotNeeded => return AppError::field("cash", e.to_string()),
        TakeError::Overflow => return AppError::field("cash", "is too large"),
    };
    AppError::Precondition {
        code,
        message: e.to_string(),
    }
}

/// Takes payment for an order in one step.
pub async fn take<
    S: TakePaymentStore
        + BalanceHoldStore
        + PaymentCheckerStore
        + CustomerPaymentStore
        + FinanceStore
        + PaymentAccountStore
        + OrganizationStore,
>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    order: SalesOrderId,
    input: &TakeInput,
) -> AppResult<PaymentTaking> {
    let org = principal.organization_id();
    let ctx = store
        .order_context(org, order)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    let site = ctx.site_id;
    principal.require_at(Permission::FinanceCounter, site)?;
    if let Some(done) = store
        .replayed_taking(&principal.command(request_id.clone(), Some(key.clone())))
        .await?
    {
        return Ok(done);
    }
    if matches!(ctx.status.as_str(), "draft" | "cancelled") {
        return Err(AppError::InvalidState(format!(
            "payment is taken for a confirmed order; this one is {}",
            ctx.status.replace('_', " ")
        )));
    }
    if ctx.hold_over {
        return Err(AppError::Precondition {
            code: "HOLD_EXPIRED",
            message: "the order's 4-hour hold ran out: confirm it again first".into(),
        });
    }
    let mut errors = Vec::new();
    let balance = amount(&mut errors, "balance", input.balance.as_deref());
    let cash = amount(&mut errors, "cash", input.cash.as_deref());
    let codes: Vec<&str> = input
        .mpesa_codes
        .iter()
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .collect();
    if codes.len() > MAX_MPESA {
        errors.push(fe("mpesa_codes", format!("at most {MAX_MPESA} codes")));
    }
    if balance.is_zero() && cash.is_zero() && codes.is_empty() {
        errors.push(fe("cash", "add the balance, an M-Pesa code or cash"));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    if !balance.is_zero() {
        principal.require_at(Permission::CustomersBalanceUse, site)?;
        if !store
            .overdue_items(org, ctx.customer_id, Some(crate::opening_invoices::today()))
            .await?
            .is_empty()
        {
            return Err(AppError::Precondition {
                code: "OVERDUE_INVOICES",
                message: "the customer has overdue invoices: using their balance on this \
                          order needs an override, from Balance on the order"
                    .into(),
            });
        }
    }
    if !codes.is_empty() {
        principal.require_at(Permission::CustomersPaymentConfirm, site)?;
        if store.wrong_codes(org, principal.user_id).await? >= MAX_WRONG_CODES {
            return Err(AppError::Precondition {
                code: "CODES_STOPPED",
                message: format!(
                    "{MAX_WRONG_CODES} wrong codes today: the head of branch has been told and \
                     can let you try again"
                ),
            });
        }
    }

    // Each code: a waiting receipt at this branch, else the step is refused (and a wrong code
    // counts, as at the seller's check).
    let mut receipts = Vec::with_capacity(codes.len());
    for (i, raw) in codes.iter().enumerate() {
        let code = code_from_input(raw).map(|(c, _)| c);
        let found = match &code {
            Some(c) => store.receipt_by_code(org, c).await?,
            None => None,
        };
        let usable = found
            .as_ref()
            .is_some_and(|r| r.status == ReceiptStatus::Waiting);
        if !usable {
            // Counted and explained by the seller's check, which records nothing else.
            let outcome = store
                .check_code(
                    &principal.command(request_id.clone(), None),
                    &CodeCheck {
                        branch: site,
                        customer: ctx.customer_id,
                        code: code.clone(),
                        receipt: None,
                        expected: None,
                        from_message: false,
                    },
                )
                .await?;
            return Err(AppError::Precondition {
                code: "MPESA_CODE",
                message: format!("M-Pesa code {}: {}", i + 1, outcome.message),
            });
        }
        let (Some(c), Some(r)) = (code, found) else {
            return Err(AppError::internal("usable receipt missing"));
        };
        if receipts
            .iter()
            .any(|(_, seen): &(crate::ports::payment_checker::Receipt, String)| *seen == c)
        {
            return Err(AppError::field(
                "mpesa_codes",
                "the same code is given twice",
            ));
        }
        if r.branch_id != site {
            return Err(AppError::Precondition {
                code: "MPESA_OTHER_BRANCH",
                message: format!(
                    "{} was paid to {}'s account: confirm it with Check code, then use the \
                     balance",
                    c, r.branch_name
                ),
            });
        }
        receipts.push((r, c));
    }

    let due = ctx.uninvoiced.checked_sub(ctx.held).unwrap_or(Money::ZERO);
    let amounts: Vec<Money> = receipts.iter().map(|(r, _)| r.amount).collect();
    let parts = split(
        due,
        balance,
        &amounts,
        (!cash.is_zero()).then_some(cash),
        input.keep_change,
    )
    .map_err(refused)?;

    let mut mpesa = Vec::with_capacity(receipts.len());
    for ((r, code), held) in receipts.into_iter().zip(&parts.mpesa_held) {
        let payment = prepare_payment(
            store,
            principal,
            PaymentInput {
                customer: Some(ctx.customer_id),
                branch: Some(r.branch_id),
                method: Some(r.account_kind.method().as_str().to_owned()),
                date: Some(r.received_on.to_string()),
                amount: Some(r.amount.to_string()),
                reference: Some(code.clone()),
                paid_by: r.payer_name.clone(),
                note: Some(format!("Taken for order {}", ctx.order_number)),
                by_code: true,
                for_order: true,
                ..PaymentInput::default()
            },
        )
        .await?;
        mpesa.push(TakeMpesa {
            receipt: r.id,
            code,
            payment,
            held: *held,
        });
    }
    let cash = if parts.cash_recorded.is_zero() {
        None
    } else {
        let payment = prepare_payment(
            store,
            principal,
            PaymentInput {
                customer: Some(ctx.customer_id),
                branch: Some(site),
                method: Some("cash".into()),
                amount: Some(parts.cash_recorded.to_string()),
                note: Some(format!("Taken for order {}", ctx.order_number)),
                at_counter: true,
                for_order: true,
                ..PaymentInput::default()
            },
        )
        .await?;
        Some(TakeCash {
            payment,
            tendered: cash,
            held: parts.cash_held,
        })
    };
    let plan = TakePlan {
        id: Uuid::now_v7(),
        order,
        customer: ctx.customer_id,
        branch: site,
        due,
        balance: parts.balance,
        mpesa,
        cash,
        change_given: parts.change_given,
        on_account: parts.on_account,
    };
    store
        .take_payment(&principal.command(request_id, Some(key)), &plan)
        .await
}

/// The order's receipts, newest first. Anyone who may take payment at its branch, or
/// finance.
pub async fn for_order<S: TakePaymentStore + BalanceHoldStore>(
    store: &S,
    principal: &Principal,
    order: SalesOrderId,
) -> AppResult<Vec<PaymentTaking>> {
    let org = principal.organization_id();
    let ctx = store
        .order_context(org, order)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    principal
        .require_at(Permission::FinanceCounter, ctx.site_id)
        .or_else(|_| principal.require_at(Permission::OrderCreate, ctx.site_id))
        .or_else(|_| principal.require(Permission::FinanceRead))
        .or_else(|_| principal.require(Permission::FinanceManage))?;
    store.takings_for_order(org, order).await
}

/// Undoes a receipt: its holds are released and the money stays on the customer's account.
/// Requires `finance.counter` at the branch and a reason.
pub async fn undo<S: TakePaymentStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<PaymentTaking> {
    let found = store
        .get_taking(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("payment receipt"))?;
    principal.require_at(Permission::FinanceCounter, found.branch_id)?;
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    let Some(reason) = reason else {
        return Err(AppError::field("reason", "say why the payment is undone"));
    };
    if reason.chars().count() > 500 {
        return Err(AppError::field("reason", "is at most 500 characters"));
    }
    if found.status != "taken" {
        return Err(AppError::InvalidState(
            "the receipt is already undone".into(),
        ));
    }
    store
        .undo_taking(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            reason,
        )
        .await
}
