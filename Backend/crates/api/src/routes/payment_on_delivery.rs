//! Payment on delivery (plan `finance-revision` section 6, F4; ADR 0021).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::credit::parse_date;
use medina_application::payment_on_delivery as pod;
use medina_domain::shared::ids::{BranchId, DeliveryRunId, PaymentReceiptId, SalesOrderId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::payment_on_delivery::{
    ConfirmWaitingDto, ConfirmWaitingRequest, DriverLinkDto, DriverRunDto, FinanceDayDto,
    OrderPaymentDto, PaymentReleaseDto, PaymentReleaseRequest, RunCashDto, WaitingPaymentDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// The order's payment: what is still to pay, whether the customer pays first, releases.
#[utoipa::path(get, path = "/api/v1/sales-orders/{order_id}/payment", operation_id = "get_order_payment", tag = "finance", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses((status = 200, body = OrderPaymentDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn order_payment(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(order_id): ApiPath<Uuid>,
) -> Result<Json<OrderPaymentDto>, ApiError> {
    let found = pod::order_payment(&state.directory, &p, SalesOrderId::from_uuid(order_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into()))
}

/// Lets a cash-terms order go before payment, with a reason: `hand_over_early` at the
/// counter, or `deliver_on_credit` before the driver leaves. Requires
/// `customers.balance.override` at the order's branch (head of branch). Listed on the day's
/// exceptions.
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/payment-releases", operation_id = "release_order_payment", tag = "finance", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    request_body = PaymentReleaseRequest,
    responses(
        (status = 201, body = PaymentReleaseDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "RELEASED, ORDER_PAID, NOT_CASH_TERMS or DRIVER_LEFT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn release(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(order_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PaymentReleaseRequest>,
) -> Result<(StatusCode, Json<PaymentReleaseDto>), ApiError> {
    let r = pod::release(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SalesOrderId::from_uuid(order_id),
        &req.kind,
        Some(&req.reason),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(r.into())))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct WaitingQuery {
    pub branch_id: Option<Uuid>,
}

/// Payments waiting for their order, oldest first, with the branch's open cash orders they
/// may pay (exact matches first). Requires `customers.payment.confirm` (at its branches) or
/// finance.
#[utoipa::path(get, path = "/api/v1/payments/waiting", operation_id = "list_waiting_payments", tag = "finance", security(("bearer" = [])),
    params(WaitingQuery),
    responses((status = 200, body = Vec<WaitingPaymentDto>), (status = 403, body = ErrorBody)))]
pub async fn waiting(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<WaitingQuery>,
) -> Result<Json<Vec<WaitingPaymentDto>>, ApiError> {
    let found = pod::waiting(&state.directory, &p, q.branch_id.map(BranchId::from_uuid))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

/// Confirms a waiting payment for one order: the order is paid, or "KES 500 still to pay",
/// or the extra stays on the customer's account. Requires `customers.payment.confirm` at the
/// order's branch.
#[utoipa::path(post, path = "/api/v1/payments/waiting/{receipt_id}/confirm", operation_id = "confirm_waiting_payment", tag = "finance", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ConfirmWaitingRequest,
    responses(
        (status = 200, body = ConfirmWaitingDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "CUSTOMER_CODE_NEEDED, NOT_WAITING, ORDER_PAID or ORDER_CHANGED"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn confirm_waiting(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(receipt_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ConfirmWaitingRequest>,
) -> Result<Json<ConfirmWaitingDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.payment.confirm_waiting",
        &receipt_id.to_string(),
        &req,
    )?;
    let done = pod::confirm_waiting(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        PaymentReceiptId::from_uuid(receipt_id),
        SalesOrderId::from_uuid(req.order_id),
        req.customer_code_end.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(done.into()))
}

/// A new private link for the run's driver (the old one stops working). Requires
/// `inventory.dispatch.post` at the run's branch. The token is shown once.
#[utoipa::path(post, path = "/api/v1/delivery-runs/{run_id}/driver-link", operation_id = "create_driver_link", tag = "sales", security(("bearer" = [])),
    params(("run_id" = Uuid, Path)),
    responses((status = 201, body = DriverLinkDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)))]
pub async fn create_link(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(run_id): ApiPath<Uuid>,
) -> Result<(StatusCode, Json<DriverLinkDto>), ApiError> {
    let token = pod::create_driver_link(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        DeliveryRunId::from_uuid(run_id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(DriverLinkDto {
            path: format!("/driver/{token}"),
            token,
        }),
    ))
}

/// Cancels the run's driver link: the page shows nothing from then on.
#[utoipa::path(post, path = "/api/v1/delivery-runs/{run_id}/driver-link/cancel", operation_id = "cancel_driver_link", tag = "sales", security(("bearer" = [])),
    params(("run_id" = Uuid, Path)),
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn cancel_link(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(run_id): ApiPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    pod::cancel_driver_link(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        DeliveryRunId::from_uuid(run_id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(StatusCode::NO_CONTENT)
}

/// The driver's page, opened by the private link (no sign-in; BD-64): each stop and what to
/// collect, read-only. 404 once the link is cancelled or the run is finished.
#[utoipa::path(get, path = "/api/v1/driver-runs/{token}", operation_id = "get_driver_run", tag = "sales",
    params(("token" = String, Path)),
    responses((status = 200, body = DriverRunDto), (status = 404, body = ErrorBody)))]
pub async fn driver_run(
    State(state): State<AppState>,
    ctx: RequestContext,
    ApiPath(token): ApiPath<String>,
) -> Result<Json<DriverRunDto>, ApiError> {
    let run = pod::driver_run(&state.directory, &token)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

/// The run's expected / collected / difference. Requires `inventory.dispatch.post` at its
/// branch, or finance.
#[utoipa::path(get, path = "/api/v1/delivery-runs/{run_id}/cash", operation_id = "get_run_cash", tag = "sales", security(("bearer" = [])),
    params(("run_id" = Uuid, Path)),
    responses((status = 200, body = RunCashDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn run_cash(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(run_id): ApiPath<Uuid>,
) -> Result<Json<RunCashDto>, ApiError> {
    let found = pod::run_cash(&state.directory, &p, DeliveryRunId::from_uuid(run_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DayQuery {
    /// `YYYY-MM-DD`; default today (Nairobi).
    pub date: Option<String>,
}

/// Finance's same-day list: orders delivered and paid but not invoiced, the runs' cash with
/// any driver shortage, and the orders let go before payment. Requires `finance.read` or
/// `finance.manage` (a head of branch sees their branches' runs and releases).
#[utoipa::path(get, path = "/api/v1/finance/day", operation_id = "get_finance_day", tag = "finance", security(("bearer" = [])),
    params(DayQuery),
    responses((status = 200, body = FinanceDayDto), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn finance_day(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<DayQuery>,
) -> Result<Json<FinanceDayDto>, ApiError> {
    let day = q
        .date
        .as_deref()
        .map(|d| {
            parse_date(d).ok_or_else(|| {
                medina_application::AppError::field("date", "must be a date, YYYY-MM-DD")
            })
        })
        .transpose()
        .map_err(|e| ctx.err(e))?;
    let found = pod::finance_day(&state.directory, &p, day)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into()))
}
