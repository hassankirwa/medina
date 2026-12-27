//! Balance holds (plan `finance-revision` F3: 4.2 to 4.6, 9).
//!
//! - **Use balance** (`customers.balance.use` at the order's branch): the salesperson sets the
//!   customer's confirmed money aside for an order, naming who at the customer agreed. Only
//!   confirmed money (FR7), never more than the order still has to invoice, VAT included
//!   (4.2.3). Money received at the selling branch is taken first, oldest first; one hold per
//!   credit it comes from. Nobody else can use it: the database refuses money already held.
//! - **Another branch** (4.4): a hold on money received elsewhere waits for a Balance approver
//!   at the selling branch (`customers.balance.approve`). One who asked may confirm their own
//!   request as a separate step, logged as self-confirmed, unless the credit control setting
//!   `balance_approver_must_differ` is on.
//! - **Overdue invoices** (4.2.9): the overdue items are shown first. Using the money on a new
//!   order instead needs a reason and someone else with `customers.balance.override` (head of
//!   branch, director).
//! - **Issue** (4.2.4): the invoice takes the order's holds in the same transaction, up to what
//!   it owes; what is left waits for the next invoice. Nothing more to invoice releases the
//!   rest. Cancelling or reducing the order cuts its holds in the same transaction (database
//!   trigger). Orders awaiting approval lose their holds with their 4-hour stock hold.
//! - **Release** with a reason: the salesperson at the branch, an approver there, or finance.
//!   Finance re-allocating or reversing held money is refused until the hold is released
//!   (4.2.7, 4.2.8).
//! - **An unpaid invoice** (4.3): the available money is matched to it at once, with the same
//!   rules; another branch's money needs the user to be a Balance approver at the invoice's
//!   branch (self-confirmed, logged).

use medina_domain::finance::money::Money;
use medina_domain::identity::{BranchScope, Permission};
use medina_domain::shared::ids::{
    BranchId, CustomerBalanceHoldId, FinanceLineId, SalesInvoiceId, SalesOrderId,
};
use time::{Date, Month};

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult, FieldError};
use crate::finance_settings::effective_credit_control;
use crate::identity::Principal;
use crate::opening_invoices::today;
use crate::ports::balance_holds::{
    BalanceHold, BalanceHoldStore, CrossBranchUse, HoldFilter, HoldStatus, InvoiceUse, NewHold,
    OrderBalance,
};
use crate::ports::payment_checker::{Confirmation, CreditLine, CustomerMoney, PaymentCheckerStore};
use crate::ports::settings::SettingsStore;
use crate::supplier_bills::{fe, text};

/// What a request to use a balance carries.
#[derive(Debug, Clone, Default)]
pub struct UseInput {
    pub amount: Option<String>,
    /// Take it from this credit only.
    pub source_line_id: Option<FinanceLineId>,
    pub agreed_by: Option<String>,
    /// Needed when the customer has an overdue invoice.
    pub reason: Option<String>,
}

fn amount_of(errors: &mut Vec<FieldError>, raw: Option<&str>) -> Option<Money> {
    match raw.map(str::trim).filter(|t| !t.is_empty()) {
        None => {
            errors.push(fe("amount", "is required"));
            None
        }
        Some(t) => match Money::parse("amount", t) {
            Ok(m) if m.is_zero() => {
                errors.push(fe("amount", "must be more than zero"));
                None
            }
            Ok(m) => Some(m),
            Err(e) => {
                errors.push(fe("amount", e.to_string()));
                None
            }
        },
    }
}

fn sub(a: Money, b: Money) -> Money {
    a.checked_sub(b).unwrap_or(Money::ZERO)
}

/// What is free on a credit: confirmed, less what is held.
fn free(c: &CreditLine) -> Money {
    if c.confirmation == Confirmation::Waiting {
        Money::ZERO
    } else {
        sub(c.open, c.held)
    }
}

/// Credits to take `amount` from: the one named, else the branch's own first, then the
/// others, oldest first. `None` when they do not cover it.
pub fn pick_credits(
    credits: &[CreditLine],
    amount: Money,
    branch: BranchId,
    only: Option<FinanceLineId>,
) -> Option<Vec<(CreditLine, Money)>> {
    let mut usable: Vec<&CreditLine> = credits
        .iter()
        .filter(|c| only.is_none_or(|l| l == c.line_id) && !free(c).is_zero())
        .collect();
    // Stable: the store lists them oldest first.
    usable.sort_by_key(|c| c.branch_id != Some(branch));
    let mut left = amount;
    let mut out = Vec::new();
    for c in usable {
        if left.is_zero() {
            break;
        }
        let take = free(c).min(left);
        left = sub(left, take);
        out.push((c.clone(), take));
    }
    left.is_zero().then_some(out)
}

async fn must_differ<S: SettingsStore>(store: &S, principal: &Principal) -> AppResult<bool> {
    Ok(effective_credit_control(store, principal.organization_id())
        .await?
        .is_some_and(|c| c.balance_approver_must_differ))
}

/// The branches a user sees holds of: finance everywhere; else where they use, approve or
/// override balances. `None`: every branch.
fn reach(principal: &Principal) -> AppResult<Option<Vec<BranchId>>> {
    if principal.require(Permission::FinanceRead).is_ok()
        || principal.require(Permission::FinanceManage).is_ok()
    {
        return Ok(None);
    }
    let any = [
        Permission::CustomersBalanceUse,
        Permission::CustomersBalanceApprove,
        Permission::CustomersBalanceOverride,
    ];
    if !any.iter().any(|p| principal.require_somewhere(*p).is_ok()) {
        return Err(AppError::Forbidden(
            "missing permission customers.balance.use".into(),
        ));
    }
    Ok(match principal.access.branch_scope() {
        BranchScope::All => None,
        BranchScope::Only(set) => Some(set.iter().copied().collect()),
    })
}

fn sees(reach: &Option<Vec<BranchId>>, hold: &BalanceHold) -> bool {
    reach.as_ref().is_none_or(|b| {
        b.contains(&hold.selling_branch_id)
            || hold.receiving_branch_id.is_some_and(|r| b.contains(&r))
    })
}

async fn order_balance<S: BalanceHoldStore + PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    order: SalesOrderId,
) -> AppResult<OrderBalance> {
    let org = principal.organization_id();
    let ctx = store
        .order_context(org, order)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    let money = store.customer_money(org, ctx.customer_id).await?;
    let holds = store
        .list_holds(
            org,
            &HoldFilter {
                order: Some(order),
                ..HoldFilter::default()
            },
        )
        .await?;
    Ok(OrderBalance {
        still_to_pay: sub(ctx.uninvoiced, ctx.held),
        order: ctx,
        money,
        holds,
    })
}

/// The order's money: what is still to pay, the customer's available balance, overdue
/// invoices and the order's holds. Anyone who may sell or use balances at the order's branch.
pub async fn for_order<S: BalanceHoldStore + PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    order: SalesOrderId,
) -> AppResult<OrderBalance> {
    let out = order_balance(store, principal, order).await?;
    let site = out.order.site_id;
    principal
        .require_at(Permission::CustomersBalanceUse, site)
        .or_else(|_| principal.require_at(Permission::CustomersBalanceApprove, site))
        .or_else(|_| principal.require_at(Permission::OrderCreate, site))
        .or_else(|_| principal.require(Permission::FinanceRead))
        .or_else(|_| principal.require(Permission::FinanceManage))?;
    Ok(out)
}

/// Use balance on an order (4.2, 4.4).
pub async fn use_on_order<S: BalanceHoldStore + PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    order: SalesOrderId,
    input: UseInput,
) -> AppResult<OrderBalance> {
    let org = principal.organization_id();
    let ctx = store
        .order_context(org, order)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    principal.require_at(Permission::CustomersBalanceUse, ctx.site_id)?;
    if matches!(ctx.status.as_str(), "draft" | "cancelled") {
        return Err(AppError::InvalidState(format!(
            "a balance is used on a confirmed order; this one is {}",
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
    let amount = amount_of(&mut errors, input.amount.as_deref());
    let agreed_by = text(
        &mut errors,
        "agreed_by",
        input.agreed_by.as_deref(),
        200,
        true,
    );
    let reason = text(&mut errors, "reason", input.reason.as_deref(), 500, false);
    let overdue = !store
        .overdue_items(org, ctx.customer_id, Some(today()))
        .await?
        .is_empty();
    if overdue && reason.is_none() {
        errors.push(fe(
            "reason",
            "the customer has overdue invoices: say why the money goes on this order instead",
        ));
    }
    let room = sub(ctx.uninvoiced, ctx.held);
    if amount.is_some_and(|a| a > room) {
        errors.push(fe(
            "amount",
            format!("is more than the order still to pay (KES {room})"),
        ));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let (Some(amount), Some(agreed_by)) = (amount, agreed_by) else {
        return Err(AppError::internal("checked hold missing a field"));
    };
    let money = store.customer_money(org, ctx.customer_id).await?;
    let picked = pick_credits(&money.credits, amount, ctx.site_id, input.source_line_id)
        .ok_or_else(|| AppError::Precondition {
            code: "NOT_ENOUGH_BALANCE",
            message: format!(
                "the customer has KES {} confirmed and free{}",
                money.available,
                if input.source_line_id.is_some() {
                    " in all; the credit named has less"
                } else {
                    ""
                }
            ),
        })?;
    let holds: Vec<NewHold> = picked
        .into_iter()
        .map(|(c, take)| NewHold {
            id: CustomerBalanceHoldId::new(),
            customer: ctx.customer_id,
            order,
            source_line: c.line_id,
            amount: take,
            receiving_branch: c.branch_id,
            selling_branch: ctx.site_id,
            cross_branch: c.branch_id != Some(ctx.site_id),
            overdue,
            reason: reason.clone(),
            agreed_by: agreed_by.clone(),
        })
        .collect();
    let meta = principal.command(request_id, Some(key));
    store.create_holds(&meta, &holds).await?;
    order_balance(store, principal, order).await
}

/// Confirms a waiting hold (4.4, 4.2.9).
pub async fn confirm<S: BalanceHoldStore + SettingsStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: CustomerBalanceHoldId,
    expected_version: i32,
) -> AppResult<BalanceHold> {
    let hold = store
        .get_hold(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("balance hold"))?;
    let branch = hold.selling_branch_id;
    let own = hold.requested_by == principal.user_id;
    if hold.overdue {
        principal.require_at(Permission::CustomersBalanceOverride, branch)?;
        if own {
            return Err(AppError::SelfApproval);
        }
    }
    if hold.cross_branch {
        principal.require_at(Permission::CustomersBalanceApprove, branch)?;
        if own && must_differ(store, principal).await? {
            return Err(AppError::SelfApproval);
        }
    }
    if hold.status != HoldStatus::AwaitingApproval {
        return Err(AppError::InvalidState(format!(
            "the hold is {}, not waiting",
            hold.status.as_str().replace('_', " ")
        )));
    }
    let meta = principal.command(request_id, Some(key));
    store.approve_hold(&meta, id, expected_version).await
}

/// Gives back what is left of a hold, or refuses a waiting one, with a reason.
pub async fn release<S: BalanceHoldStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: CustomerBalanceHoldId,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<BalanceHold> {
    let hold = store
        .get_hold(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("balance hold"))?;
    let branch = hold.selling_branch_id;
    principal
        .require_at(Permission::CustomersBalanceUse, branch)
        .or_else(|_| principal.require_at(Permission::CustomersBalanceApprove, branch))
        .or_else(|_| principal.require_at(Permission::CustomersBalanceOverride, branch))
        .or_else(|_| principal.require(Permission::FinanceManage))?;
    let mut errors = Vec::new();
    let reason = text(&mut errors, "reason", reason, 500, true);
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let Some(reason) = reason else {
        return Err(AppError::internal("checked release missing its reason"));
    };
    if !hold.status.is_live() {
        return Err(AppError::InvalidState(format!(
            "the hold is {}",
            hold.status.as_str()
        )));
    }
    let meta = principal.command(request_id, Some(key));
    store
        .release_hold(&meta, id, expected_version, &reason)
        .await
}

pub async fn get<S: BalanceHoldStore>(
    store: &S,
    principal: &Principal,
    id: CustomerBalanceHoldId,
) -> AppResult<BalanceHold> {
    let reach = reach(principal)?;
    store
        .get_hold(principal.organization_id(), id)
        .await?
        .filter(|h| sees(&reach, h))
        .ok_or(AppError::NotFound("balance hold"))
}

/// Holds the user may see: finance all; others those selling or received at their branches.
pub async fn list<S: BalanceHoldStore>(
    store: &S,
    principal: &Principal,
    mut filter: HoldFilter,
) -> AppResult<Vec<BalanceHold>> {
    filter.branches = reach(principal)?;
    store.list_holds(principal.organization_id(), &filter).await
}

/// The monthly "Balances used at another branch" report (4.4): finance.
pub async fn cross_branch_report<S: BalanceHoldStore>(
    store: &S,
    principal: &Principal,
    month: Option<&str>,
) -> AppResult<Vec<CrossBranchUse>> {
    principal
        .require(Permission::FinanceRead)
        .or_else(|_| principal.require(Permission::FinanceManage))?;
    let first = match month.map(str::trim).filter(|m| !m.is_empty()) {
        None => today().replace_day(1).map_err(AppError::internal)?,
        Some(m) => {
            let parsed = m.split_once('-').and_then(|(y, mo)| {
                let y: i32 = y.parse().ok()?;
                let mo: u8 = mo.parse().ok()?;
                Date::from_calendar_date(y, Month::try_from(mo).ok()?, 1).ok()
            });
            parsed.ok_or_else(|| AppError::field("month", "must be a month, YYYY-MM"))?
        }
    };
    let year = if first.month() == Month::December {
        first.year() + 1
    } else {
        first.year()
    };
    let to = Date::from_calendar_date(year, first.month().next(), 1).map_err(AppError::internal)?;
    store
        .cross_branch_uses(principal.organization_id(), first, to)
        .await
}

/// Uses the customer's available balance on an unpaid invoice now (4.3).
pub async fn use_on_invoice<S: BalanceHoldStore + PaymentCheckerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    invoice: SalesInvoiceId,
    input: UseInput,
) -> AppResult<CustomerMoney> {
    let org = principal.organization_id();
    let due = store
        .invoice_due(org, invoice)
        .await?
        .ok_or(AppError::NotFound("sales invoice"))?;
    principal.require_at(Permission::CustomersBalanceUse, due.branch)?;
    let mut errors = Vec::new();
    let amount = amount_of(&mut errors, input.amount.as_deref());
    let agreed_by = text(
        &mut errors,
        "agreed_by",
        input.agreed_by.as_deref(),
        200,
        true,
    );
    if amount.is_some_and(|a| a > due.balance_due) {
        errors.push(fe(
            "amount",
            format!(
                "is more than {} still owes (KES {})",
                due.code, due.balance_due
            ),
        ));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let (Some(amount), Some(agreed_by)) = (amount, agreed_by) else {
        return Err(AppError::internal("checked use missing a field"));
    };
    let money = store.customer_money(org, due.customer).await?;
    let picked = pick_credits(&money.credits, amount, due.branch, input.source_line_id)
        .ok_or_else(|| AppError::Precondition {
            code: "NOT_ENOUGH_BALANCE",
            message: format!(
                "the customer has KES {} confirmed and free",
                money.available
            ),
        })?;
    if picked.iter().any(|(c, _)| c.branch_id != Some(due.branch)) {
        // No hold to wait on: the person using it must be a Balance approver here.
        principal
            .require_at(Permission::CustomersBalanceApprove, due.branch)
            .map_err(|_| AppError::Precondition {
                code: "NEEDS_BALANCE_APPROVER",
                message: "part of this money was received at another branch: a Balance \
                          approver at this branch uses it, or use it on an order"
                    .into(),
            })?;
    }
    let uses: Vec<InvoiceUse> = picked
        .into_iter()
        .map(|(c, take)| InvoiceUse {
            invoice,
            source_line: c.line_id,
            amount: take,
            agreed_by: agreed_by.clone(),
            cross_branch: c.branch_id != Some(due.branch),
        })
        .collect();
    let meta = principal.command(request_id, Some(key));
    store.use_on_invoice(&meta, &uses).await?;
    store.customer_money(org, due.customer).await
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    fn m(raw: &str) -> Money {
        Money::parse("amount", raw).expect("money")
    }

    fn credit(branch: BranchId, open: &str, held: &str, confirmation: Confirmation) -> CreditLine {
        CreditLine {
            line_id: FinanceLineId::new(),
            payment_id: None,
            document: "RCP".into(),
            date: date!(2026 - 12 - 01),
            method: Some("cash".into()),
            branch_id: Some(branch),
            branch_name: None,
            recorded_by: None,
            open: m(open),
            held: m(held),
            refunding: Money::ZERO,
            confirmation,
            checked_by_name: None,
        }
    }

    #[test]
    fn takes_the_branch_own_money_first_and_skips_waiting_and_held() {
        let here = BranchId::new();
        let there = BranchId::new();
        let credits = vec![
            credit(there, "5000", "0", Confirmation::Cash),
            credit(here, "1000", "400", Confirmation::Cash),
            credit(here, "9000", "0", Confirmation::Waiting),
            credit(here, "700", "0", Confirmation::Statement),
        ];
        let picked = pick_credits(&credits, m("2000"), here, None).expect("covered");
        let parts: Vec<(Option<BranchId>, Money)> =
            picked.iter().map(|(c, t)| (c.branch_id, *t)).collect();
        assert_eq!(
            parts,
            vec![
                (Some(here), m("600")),
                (Some(here), m("700")),
                (Some(there), m("700")),
            ]
        );
    }

    #[test]
    fn refuses_when_the_free_money_does_not_cover_it() {
        let here = BranchId::new();
        let credits = vec![credit(here, "1000", "999", Confirmation::Cash)];
        assert!(pick_credits(&credits, m("2"), here, None).is_none());
        let named = credits[0].line_id;
        assert!(pick_credits(&credits, m("1"), here, Some(named)).is_some());
        assert!(pick_credits(&credits, m("1"), here, Some(FinanceLineId::new())).is_none());
    }

    #[test]
    fn statuses_read_back() {
        for s in [
            HoldStatus::AwaitingApproval,
            HoldStatus::Held,
            HoldStatus::Applied,
            HoldStatus::Released,
        ] {
            assert_eq!(HoldStatus::parse(s.as_str()), Some(s));
        }
        assert!(HoldStatus::Held.is_live() && !HoldStatus::Applied.is_live());
    }
}
