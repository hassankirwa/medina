//! Payment on delivery (plan `finance-revision` section 6, F4; ADR 0021).
//!
//! - Goods may travel unpaid; they are not handed over unpaid. A customer on cash terms pays
//!   before the counter hands goods over and before a stop is marked delivered (the stores
//!   refuse it inside those commands, so no route gets round it).
//! - The head of branch (`customers.balance.override` at the order's branch) may let an order
//!   go early with a reason, or allow delivery on credit before the driver leaves. Releases
//!   are kept and listed as the day's exceptions.
//! - Payments waiting: each M-Pesa or Gulf payment not yet matched, with the open cash orders
//!   of its branch. One click confirms an exact single match. Several orders of the same amount
//!   need the last 4 characters of the customer's code; too little leaves the rest still to
//!   pay; too much leaves the extra on the customer's account. One payment, one order.
//! - The driver's page (BD-64, changing BD-49): a private link per run, read-only, showing
//!   each stop and what to collect; nothing once the run closes or the link is cancelled.

use medina_domain::finance::money::Money;
use medina_domain::identity::{BranchScope, Permission};
use medina_domain::shared::ids::{BranchId, DeliveryRunId, PaymentReceiptId, SalesOrderId};
use time::Date;
use uuid::Uuid;

use crate::context::IdempotencyKey;
use crate::customer_payments::{PaymentInput, prepare_payment};
use crate::delivery::get_run;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::payment_checker::{device_token, sha256_hex};
use crate::ports::customer_payments::CustomerPaymentStore;
use crate::ports::delivery::DeliveryStore;
use crate::ports::finance::FinanceStore;
use crate::ports::payment_accounts::PaymentAccountStore;
use crate::ports::payment_checker::{PaymentCheckerStore, ReceiptStatus};
use crate::ports::payment_on_delivery::{
    DriverRun, PaymentOnDeliveryStore, PaymentRelease, ReleaseKind, RunCash, ToInvoice,
    WaitingPayment,
};
use crate::ports::store::OrganizationStore;
use crate::ports::take_payment::{PaymentTaking, TakeMpesa, TakePaymentStore, TakePlan};

/// The branches a user works with for `permission`: `None` is every branch.
fn reach(principal: &Principal, permission: Permission) -> AppResult<Option<Vec<BranchId>>> {
    if principal.require(Permission::FinanceRead).is_ok()
        || principal.require(Permission::FinanceManage).is_ok()
    {
        return Ok(None);
    }
    principal.require_somewhere(permission)?;
    Ok(match principal.access.branch_scope() {
        BranchScope::All => None,
        BranchScope::Only(set) => Some(
            set.iter()
                .copied()
                .filter(|b| principal.require_at(permission, *b).is_ok())
                .collect(),
        ),
    })
}

/// Lets an order go early (`hand_over_early`) or be delivered on credit
/// (`deliver_on_credit`, before its run leaves), with a reason. Requires
/// `customers.balance.override` at the order's branch.
pub async fn release<S: PaymentOnDeliveryStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    order: SalesOrderId,
    kind: &str,
    reason: Option<&str>,
) -> AppResult<PaymentRelease> {
    let org = principal.organization_id();
    let p = store
        .order_payment(org, order)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    principal.require_at(Permission::CustomersBalanceOverride, p.site_id)?;
    let kind = ReleaseKind::parse(kind.trim())
        .ok_or_else(|| AppError::field("kind", "is hand_over_early or deliver_on_credit"))?;
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    let Some(reason) = reason else {
        return Err(AppError::field(
            "reason",
            "say why the order goes before payment",
        ));
    };
    if reason.chars().count() > 500 {
        return Err(AppError::field("reason", "is at most 500 characters"));
    }
    if matches!(p.status.as_str(), "draft" | "cancelled") {
        return Err(AppError::InvalidState(format!(
            "the order is {}",
            p.status.replace('_', " ")
        )));
    }
    if !p.cash_terms {
        return Err(AppError::Precondition {
            code: "NOT_CASH_TERMS",
            message: format!("{} buys on credit: nothing to release", p.customer_name),
        });
    }
    if p.due.is_zero() {
        return Err(AppError::Precondition {
            code: "ORDER_PAID",
            message: "the order is paid: nothing to release".into(),
        });
    }
    if kind == ReleaseKind::DeliverOnCredit && store.on_dispatched_run(org, order).await? {
        return Err(AppError::Precondition {
            code: "DRIVER_LEFT",
            message: "delivery on credit is decided before the driver leaves".into(),
        });
    }
    store
        .release(&principal.command(request_id, None), order, kind, reason)
        .await
}

/// Payments waiting for their order at the branches the user confirms payments at (finance:
/// every branch), oldest first.
pub async fn waiting<S: PaymentOnDeliveryStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
) -> AppResult<Vec<WaitingPayment>> {
    let reach = reach(principal, Permission::CustomersPaymentConfirm)?;
    let branches = match (branch, reach) {
        (Some(b), Some(set)) if !set.contains(&b) => {
            return Err(AppError::Forbidden(
                "missing permission customers.payment.confirm at the branch".into(),
            ));
        }
        (Some(b), _) => Some(vec![b]),
        (None, r) => r,
    };
    store
        .waiting_payments(principal.organization_id(), branches)
        .await
}

/// What the confirm said.
#[derive(Debug, Clone)]
pub struct Confirmed {
    pub taking: PaymentTaking,
    /// `paid`, `short` or `extra`.
    pub result: &'static str,
    pub message: String,
}

/// Confirms a waiting payment for one order (one click on an exact single match).
#[allow(clippy::too_many_arguments)]
pub async fn confirm_waiting<
    S: PaymentOnDeliveryStore
        + TakePaymentStore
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
    receipt: PaymentReceiptId,
    order: SalesOrderId,
    customer_code_end: Option<&str>,
) -> AppResult<Confirmed> {
    let org = principal.organization_id();
    let p = store
        .order_payment(org, order)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    principal.require_at(Permission::CustomersPaymentConfirm, p.site_id)?;
    if let Some(done) = store
        .replayed_taking(&principal.command(request_id.clone(), Some(key.clone())))
        .await?
    {
        return Ok(outcome(done));
    }
    let waiting = store.waiting_payments(org, Some(vec![p.site_id])).await?;
    let Some(w) = waiting.iter().find(|w| w.receipt_id == receipt) else {
        return Err(AppError::Precondition {
            code: "NOT_WAITING",
            message: "the payment is not waiting at this order's branch: it was confirmed, or \
                      arrived elsewhere"
                .into(),
        });
    };
    if matches!(p.status.as_str(), "draft" | "cancelled") || p.due.is_zero() {
        return Err(AppError::Precondition {
            code: "ORDER_PAID",
            message: "the order has nothing left to pay".into(),
        });
    }
    // Two or more orders of this amount: the customer's code tells them apart.
    let same: usize = w.candidates.iter().filter(|c| c.exact).count();
    if same > 1 && p.due == w.amount {
        let given = customer_code_end
            .map(|c| c.trim().to_ascii_uppercase())
            .unwrap_or_default();
        let end: String = p
            .customer_code
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if given.is_empty() {
            return Err(AppError::Precondition {
                code: "CUSTOMER_CODE_NEEDED",
                message: format!(
                    "{same} orders wait for KES {}: type the last 4 characters of the \
                     customer's code",
                    w.amount
                ),
            });
        }
        if given != end.to_ascii_uppercase() {
            return Err(AppError::field(
                "customer_code_end",
                "is not this order's customer",
            ));
        }
    }
    let receipt_row = store
        .list_receipts(org, Some(p.site_id), Some(ReceiptStatus::Waiting), 1000)
        .await?
        .into_iter()
        .find(|r| r.id == receipt)
        .ok_or(AppError::NotFound("payment"))?;
    let code = receipt_row
        .code
        .clone()
        .ok_or_else(|| AppError::Precondition {
            code: "NO_CODE",
            message: "the payment has no code to record it by".into(),
        })?;
    let payment = prepare_payment(
        store,
        principal,
        PaymentInput {
            customer: Some(p.customer_id),
            branch: Some(receipt_row.branch_id),
            method: Some(receipt_row.account_kind.method().as_str().to_owned()),
            date: Some(receipt_row.received_on.to_string()),
            amount: Some(receipt_row.amount.to_string()),
            reference: Some(code.clone()),
            paid_by: receipt_row.payer_name.clone(),
            note: Some(format!(
                "Confirmed from Payments waiting for SO-{:05}",
                p.order_number
            )),
            by_code: true,
            for_order: true,
            ..PaymentInput::default()
        },
    )
    .await?;
    let held = receipt_row.amount.min(p.due);
    let extra = receipt_row.amount.checked_sub(held).unwrap_or(Money::ZERO);
    let taking = store
        .take_payment(
            &principal.command(request_id, Some(key)),
            &TakePlan {
                id: Uuid::now_v7(),
                order,
                customer: p.customer_id,
                branch: p.site_id,
                due: p.due,
                balance: Money::ZERO,
                mpesa: vec![TakeMpesa {
                    receipt,
                    code,
                    payment,
                    held,
                }],
                cash: None,
                change_given: Money::ZERO,
                on_account: extra,
            },
        )
        .await?;
    Ok(outcome(taking))
}

/// What a confirmed payment did to its order: paid, short (still to pay) or extra (on the
/// customer's account).
fn outcome(taking: PaymentTaking) -> Confirmed {
    let held = taking
        .lines
        .iter()
        .try_fold(Money::ZERO, |a, l| a.checked_add(l.held))
        .unwrap_or(Money::ZERO);
    let short = taking.due.checked_sub(held).unwrap_or(Money::ZERO);
    let (result, message) = if !short.is_zero() {
        ("short", format!("KES {short} still to pay"))
    } else if !taking.on_account.is_zero() {
        (
            "extra",
            format!(
                "Paid. KES {} extra is on the customer's account",
                taking.on_account
            ),
        )
    } else {
        ("paid", "Paid".to_owned())
    };
    Confirmed {
        taking,
        result,
        message,
    }
}

/// A new private link for the run's driver; the old one stops working. Requires
/// `inventory.dispatch.post` at the run's branch. The token is shown once.
pub async fn create_driver_link<S: DeliveryStore + PaymentOnDeliveryStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    run: DeliveryRunId,
) -> AppResult<String> {
    let found = get_run(store, principal, run).await?;
    principal.require_at(Permission::DispatchPost, found.site_id)?;
    let token = device_token();
    store
        .create_driver_link(
            &principal.command(request_id, None),
            run,
            &sha256_hex(&token),
        )
        .await?;
    Ok(token)
}

pub async fn cancel_driver_link<S: DeliveryStore + PaymentOnDeliveryStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    run: DeliveryRunId,
) -> AppResult<()> {
    let found = get_run(store, principal, run).await?;
    principal.require_at(Permission::DispatchPost, found.site_id)?;
    store
        .cancel_driver_link(&principal.command(request_id, None), run)
        .await
}

/// The driver's page: no sign-in, the link is the key. `NOT_FOUND` for an unknown, cancelled
/// or finished run's link: the page then shows nothing.
pub async fn driver_run<S: PaymentOnDeliveryStore>(store: &S, token: &str) -> AppResult<DriverRun> {
    let token = token.trim();
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::NotFound("driver link"));
    }
    store
        .driver_run(&sha256_hex(token))
        .await?
        .ok_or(AppError::NotFound("driver link"))
}

/// A run's expected / collected / difference. Requires `inventory.dispatch.post` at its branch,
/// or finance.
pub async fn run_cash<S: DeliveryStore + PaymentOnDeliveryStore>(
    store: &S,
    principal: &Principal,
    run: DeliveryRunId,
) -> AppResult<RunCash> {
    let found = get_run(store, principal, run).await?;
    principal
        .require_at(Permission::DispatchPost, found.site_id)
        .or_else(|_| principal.require(Permission::FinanceRead))
        .or_else(|_| principal.require(Permission::FinanceManage))?;
    store
        .run_cash(principal.organization_id(), run)
        .await?
        .ok_or(AppError::NotFound("delivery run"))
}

/// Finance's day: orders delivered and paid but not invoiced, the runs' cash, and the
/// releases given.
pub struct FinanceDay {
    pub day: Date,
    pub to_invoice: Vec<ToInvoice>,
    pub runs: Vec<RunCash>,
    pub releases: Vec<PaymentRelease>,
}

/// Requires `finance.read` or `finance.manage`; a head of branch sees their branches' runs
/// and releases (`customers.balance.override`).
pub async fn finance_day<S: PaymentOnDeliveryStore>(
    store: &S,
    principal: &Principal,
    day: Option<Date>,
) -> AppResult<FinanceDay> {
    let org = principal.organization_id();
    let reach = reach(principal, Permission::CustomersBalanceOverride)?;
    let day = day.unwrap_or_else(crate::credit_rules::today_in_nairobi);
    let to_invoice = if reach.is_none() {
        store.to_invoice_on(org, day).await?
    } else {
        Vec::new()
    };
    Ok(FinanceDay {
        day,
        to_invoice,
        runs: store.runs_cash_on(org, day, reach.clone()).await?,
        releases: store.releases_on(org, day, reach).await?,
    })
}

/// An order's payment for the counter: what is still to pay and any release. Anyone who may
/// take payment or sell at its branch, or finance.
pub async fn order_payment<S: PaymentOnDeliveryStore>(
    store: &S,
    principal: &Principal,
    order: SalesOrderId,
) -> AppResult<crate::ports::payment_on_delivery::OrderPayment> {
    let p = store
        .order_payment(principal.organization_id(), order)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    principal
        .require_at(Permission::FinanceCounter, p.site_id)
        .or_else(|_| principal.require_at(Permission::OrderCreate, p.site_id))
        .or_else(|_| principal.require_at(Permission::DispatchPost, p.site_id))
        .or_else(|_| principal.require(Permission::FinanceRead))
        .or_else(|_| principal.require(Permission::FinanceManage))?;
    Ok(p)
}
