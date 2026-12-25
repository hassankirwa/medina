//! Balance holds (plan `finance-revision` F3: 4.2 to 4.6, 9).
//!
//! - An order's money: what is still to pay, the customer's available balance, overdue
//!   invoices and the order's holds.
//! - Use balance on an order: `customers.balance.use` at the order's branch. Only confirmed
//!   money, never more than the order still has to invoice. Money from another branch, or a
//!   customer with overdue invoices, waits for a second person.
//! - Confirm: another branch's money needs `customers.balance.approve` at the selling branch
//!   (one's own request allowed, logged as self-confirmed, unless the credit control setting
//!   `balance_approver_must_differ` is on); overdue needs `customers.balance.override` and
//!   someone else.
//! - Release, with a reason: staff at the branch or finance. Finance's re-allocation or
//!   reversal of held money is refused until the hold is released.
//! - The invoice takes the holds when it is issued; cancelling or reducing the order cuts them.
//! - Use balance on an unpaid invoice (4.3): a normal match, no hold.

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use medina_application::balance_holds::{self, UseInput};
use medina_application::ports::balance_holds::HoldFilter;
use medina_domain::shared::ids::{
    BranchId, CustomerBalanceHoldId, CustomerId, FinanceLineId, SalesInvoiceId, SalesOrderId,
};
use serde::Deserialize;
use time::Date;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::balance_holds::{
    BalanceHoldDto, BalanceHoldStatusDto, ConfirmHoldRequest, CrossBranchUseDto, OrderBalanceDto,
    ReleaseHoldRequest, UseBalanceRequest,
};
use crate::dto::payment_checker::CustomerMoneyDto;
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

fn day(ctx: &RequestContext, field: &str, raw: Option<&str>) -> Result<Option<Date>, ApiError> {
    match raw.map(str::trim).filter(|d| !d.is_empty()) {
        None => Ok(None),
        Some(d) => medina_application::credit::parse_date(d)
            .map(Some)
            .ok_or_else(|| ApiError::validation(ctx, field, "must be a date such as 2027-01-15")),
    }
}

fn input(req: UseBalanceRequest) -> UseInput {
    UseInput {
        amount: req.amount,
        source_line_id: req.source_line_id.map(FinanceLineId::from_uuid),
        agreed_by: req.agreed_by,
        reason: req.reason,
    }
}

/// The order's money: still to pay, the customer's available balance and its credits, overdue
/// invoices and the order's balance holds.
#[utoipa::path(get, path = "/api/v1/sales-orders/{order_id}/balance", operation_id = "get_order_balance", tag = "finance", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses((status = 200, body = OrderBalanceDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn order_balance(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<OrderBalanceDto>, ApiError> {
    balance_holds::for_order(&state.directory, &p, SalesOrderId::from_uuid(id))
        .await
        .map(|b| Json(b.into()))
        .map_err(|e| ctx.err(e))
}

/// Use the customer's confirmed balance on the order: the money is held for it and goes onto
/// its invoice when the invoice is issued.
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/balance-holds", operation_id = "use_balance_on_order", tag = "finance", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = UseBalanceRequest,
    responses(
        (status = 200, body = OrderBalanceDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (draft or cancelled), HOLD_EXPIRED, NOT_ENOUGH_BALANCE, BALANCE_TAKEN (someone used it at the same moment), HOLD_TOO_LARGE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `amount`, `agreed_by` or `reason` (required with overdue invoices)"),
    ))]
pub async fn use_on_order(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UseBalanceRequest>,
) -> Result<Json<OrderBalanceDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "customers.balance_hold.create",
        &id.to_string(),
        &req,
    )?;
    balance_holds::use_on_order(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        SalesOrderId::from_uuid(id),
        input(req),
    )
    .await
    .map(|b| Json(b.into()))
    .map_err(|e| ctx.err(e))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HoldQuery {
    pub customer_id: Option<Uuid>,
    pub order_id: Option<Uuid>,
    pub status: Option<BalanceHoldStatusDto>,
    pub selling_branch_id: Option<Uuid>,
    pub receiving_branch_id: Option<Uuid>,
    pub cross_branch: Option<bool>,
    /// Confirmed by the person who asked: the head of branch's daily list.
    pub self_approved: Option<bool>,
    /// Asked on or after (`YYYY-MM-DD`, Nairobi).
    pub from: Option<String>,
    /// Asked before (`YYYY-MM-DD`, Nairobi).
    pub to: Option<String>,
}

/// Balance holds, newest first (at most 500): finance sees all; others those selling or
/// received at their branches.
#[utoipa::path(get, path = "/api/v1/balance-holds", operation_id = "list_balance_holds", tag = "finance", security(("bearer" = [])),
    params(HoldQuery),
    responses((status = 200, body = [BalanceHoldDto]), (status = 403, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HoldQuery>,
) -> Result<Json<Vec<BalanceHoldDto>>, ApiError> {
    let filter = HoldFilter {
        customer: q.customer_id.map(CustomerId::from_uuid),
        order: q.order_id.map(SalesOrderId::from_uuid),
        status: q.status.map(Into::into),
        branches: None,
        selling_branch: q.selling_branch_id.map(BranchId::from_uuid),
        receiving_branch: q.receiving_branch_id.map(BranchId::from_uuid),
        cross_branch: q.cross_branch,
        self_approved: q.self_approved,
        from: day(&ctx, "from", q.from.as_deref())?,
        to: day(&ctx, "to", q.to.as_deref())?,
    };
    balance_holds::list(&state.directory, &p, filter)
        .await
        .map(|h| Json(h.into_iter().map(Into::into).collect()))
        .map_err(|e| ctx.err(e))
}

/// One balance hold, with its uses on invoices.
#[utoipa::path(get, path = "/api/v1/balance-holds/{hold_id}", operation_id = "get_balance_hold", tag = "finance", security(("bearer" = [])),
    params(("hold_id" = Uuid, Path)),
    responses((status = 200, body = BalanceHoldDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<BalanceHoldDto>, ApiError> {
    balance_holds::get(&state.directory, &p, CustomerBalanceHoldId::from_uuid(id))
        .await
        .map(|h| Json(h.into()))
        .map_err(|e| ctx.err(e))
}

/// Confirms a waiting hold: money from another branch (a Balance approver at the selling
/// branch), or a customer with overdue invoices (someone else with
/// `customers.balance.override`).
#[utoipa::path(post, path = "/api/v1/balance-holds/{hold_id}/confirm", operation_id = "confirm_balance_hold", tag = "finance", security(("bearer" = [])),
    params(("hold_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ConfirmHoldRequest,
    responses(
        (status = 200, body = BalanceHoldDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not waiting) or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn confirm(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ConfirmHoldRequest>,
) -> Result<Json<BalanceHoldDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "customers.balance_hold.confirm",
        &id.to_string(),
        &req,
    )?;
    balance_holds::confirm(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        CustomerBalanceHoldId::from_uuid(id),
        req.expected_version,
    )
    .await
    .map(|h| Json(h.into()))
    .map_err(|e| ctx.err(e))
}

/// Gives back what is left of a hold (a waiting one: refuses it), with a reason.
#[utoipa::path(post, path = "/api/v1/balance-holds/{hold_id}/release", operation_id = "release_balance_hold", tag = "finance", security(("bearer" = [])),
    params(("hold_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReleaseHoldRequest,
    responses(
        (status = 200, body = BalanceHoldDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (finished) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn release(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ReleaseHoldRequest>,
) -> Result<Json<BalanceHoldDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "customers.balance_hold.release",
        &id.to_string(),
        &req,
    )?;
    balance_holds::release(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        CustomerBalanceHoldId::from_uuid(id),
        req.expected_version,
        req.reason.as_deref(),
    )
    .await
    .map(|h| Json(h.into()))
    .map_err(|e| ctx.err(e))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MonthQuery {
    /// `YYYY-MM`; blank: this month.
    pub month: Option<String>,
}

/// Balances used at another branch in a month, by the invoices that took them (4.4): finance.
#[utoipa::path(get, path = "/api/v1/balance-holds/other-branch-report", operation_id = "balance_used_at_other_branch", tag = "finance", security(("bearer" = [])),
    params(MonthQuery),
    responses((status = 200, body = [CrossBranchUseDto]), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn cross_branch_report(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<MonthQuery>,
) -> Result<Json<Vec<CrossBranchUseDto>>, ApiError> {
    balance_holds::cross_branch_report(&state.directory, &p, q.month.as_deref())
        .await
        .map(|r| Json(r.into_iter().map(Into::into).collect()))
        .map_err(|e| ctx.err(e))
}

/// Uses the customer's available balance on an unpaid issued invoice now (4.3): a normal
/// match. Another branch's money needs the user to be a Balance approver at the invoice's
/// branch (logged as self-confirmed).
#[utoipa::path(post, path = "/api/v1/finance/invoices/{invoice_id}/use-balance", operation_id = "use_balance_on_invoice", tag = "finance", security(("bearer" = [])),
    params(("invoice_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = UseBalanceRequest,
    responses(
        (status = 200, body = CustomerMoneyDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NOT_ENOUGH_BALANCE, NEEDS_BALANCE_APPROVER, BALANCE_HELD, MATCH_TOO_LARGE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `amount` or `agreed_by`"),
    ))]
pub async fn use_on_invoice(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UseBalanceRequest>,
) -> Result<Json<CustomerMoneyDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "customers.balance.use_on_invoice",
        &id.to_string(),
        &req,
    )?;
    balance_holds::use_on_invoice(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        SalesInvoiceId::from_uuid(id),
        input(req),
    )
    .await
    .map(|m| Json(m.into()))
    .map_err(|e| ctx.err(e))
}
