//! Take payment (plan `finance-revision` section 6, F4; ADR 0021).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::take_payment::{self, TakeInput};
use medina_domain::shared::ids::SalesOrderId;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::take_payment::{PaymentTakingDto, TakePaymentRequest, UndoPaymentRequest};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, Auth, idempotency_key};

/// Pays the order in one step with the customer's balance, M-Pesa codes and cash: all saved
/// or none, one receipt. Requires `finance.counter` at the order's branch, plus
/// `customers.payment.confirm` for codes and `customers.balance.use` for the balance.
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/take-payment", operation_id = "take_payment", tag = "finance", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = TakePaymentRequest,
    responses(
        (status = 201, body = PaymentTakingDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NOT_ENOUGH (\"KES 500 still to pay\"), ORDER_PAID, ORDER_CHANGED, MPESA_CODE, MPESA_OTHER_BRANCH, CODE_USED, CODES_STOPPED, OVERDUE_INVOICES or NOT_ENOUGH_BALANCE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn take(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(order_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<TakePaymentRequest>,
) -> Result<(StatusCode, Json<PaymentTakingDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.payment.take",
        &order_id.to_string(),
        &req,
    )?;
    let taken = take_payment::take(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        SalesOrderId::from_uuid(order_id),
        &TakeInput {
            balance: req.balance,
            mpesa_codes: req.mpesa_codes,
            cash: req.cash,
            keep_change: req.keep_change,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(taken.into())))
}

/// The order's receipts, newest first.
#[utoipa::path(get, path = "/api/v1/sales-orders/{order_id}/payment-takings", operation_id = "list_order_payment_takings", tag = "finance", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses((status = 200, body = Vec<PaymentTakingDto>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn for_order(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(order_id): ApiPath<Uuid>,
) -> Result<Json<Vec<PaymentTakingDto>>, ApiError> {
    let found = take_payment::for_order(&state.directory, &p, SalesOrderId::from_uuid(order_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

/// Undoes a receipt with a reason: its holds are released and the money stays on the
/// customer's account. Refused once goods of the order have left. Requires `finance.counter`
/// at the branch.
#[utoipa::path(post, path = "/api/v1/payment-takings/{id}/undo", operation_id = "undo_payment_taking", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = UndoPaymentRequest,
    responses(
        (status = 200, body = PaymentTakingDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "HANDED_OVER, VERSION_CONFLICT or already undone"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn undo(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UndoPaymentRequest>,
) -> Result<Json<PaymentTakingDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.payment.undo",
        &id.to_string(),
        &req,
    )?;
    let after = take_payment::undo(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        Some(&req.reason),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(after.into()))
}
