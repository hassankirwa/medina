//! The payment checker and confirmed money (plan `finance-revision` F2: 4.1, 4.5, 5A).
//!
//! Staff (`Authorization: Bearer`):
//! - Phones: listed by finance, the director and heads of branch; proposed and cancelled with
//!   `finance.payment_checker.manage`; approved with `finance.payment_checker.approve` (never
//!   one's own proposal), which shows the pairing code once.
//! - Senders, patterns and the "not understood" list: `finance.payment_checker.manage`. A
//!   pattern is saved only with a real sample message it reads.
//! - Receipts: a seller sees their branch's (`customers.payment.confirm`) without codes.
//! - The seller's check: `customers.payment.confirm` at the seller's branch. Five wrong codes
//!   a day stop the seller until the head of branch (`finance.payment_accounts.manage`) clears
//!   them.
//! - A customer's money: available, held and waiting (`customers.read` somewhere, or finance).
//! - The hand check (4.5): `customers.payment.check`, never one's own payment.
//!
//! The phone (`Authorization: Device <token>`): pair with the director's code, check in, send
//! messages. It cannot confirm a payment, choose a customer or spend anything.

use axum::Json;
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use medina_application::payment_checker::{
    self, CodeInput, DEVICE_SCHEME, DeviceInput, MessageInput, PatternInput,
};
use medina_application::ports::payment_checker::{DeviceSession, ReceiptStatus};
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, PaymentCheckerDeviceId, PaymentMessagePatternId,
    UnreadPaymentMessageId, UserId,
};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::payment_checker::{
    ApproveDeviceRequest, CancelDeviceRequest, CheckCodeRequest, CheckerDeviceDto,
    ClearStopRequest, CodeCheckDto, CustomerMoneyDto, DeviceApprovalDto, HandCheckRequest,
    MessagePatternDto, MessagePatternRequest, PairPhoneRequest, PairedPhoneDto, PaymentReceiptDto,
    PaymentReceiptStatusDto, PhoneConfigDto, PhoneMessageResultDto, PhoneMessagesRequest,
    ProposeDeviceRequest, ResolveUnreadRequest, SenderDto, SenderRequest, StoppedSellerDto,
    UnreadMessageDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// The phone's own version, sent with each call.
pub const APP_VERSION_HEADER: &str = "X-App-Version";

/// A paired payment checker phone. Requires `Authorization: Device <token>`.
pub struct DeviceAuth(pub DeviceSession);

impl FromRequestParts<AppState> for DeviceAuth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let ctx = RequestContext::from_parts(parts);
        let unauthenticated =
            |m: &str| ctx.err(medina_application::AppError::Unauthenticated(m.into()));
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .ok_or_else(|| unauthenticated("missing Authorization header"))?
            .to_str()
            .map_err(|_| unauthenticated("malformed Authorization header"))?;
        let token = header
            .strip_prefix(DEVICE_SCHEME)
            .and_then(|t| t.strip_prefix(' '))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| unauthenticated("expected a Device token"))?;
        let version = parts
            .headers
            .get(APP_VERSION_HEADER)
            .and_then(|v| v.to_str().ok());
        let session = payment_checker::authenticate_device(&state.directory, token, version)
            .await
            .map_err(|e| ctx.err(e))?;
        Ok(Self(session))
    }
}

// ---------------------------------------------------------------------------------------
// Phones

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeviceQuery {
    pub branch_id: Option<Uuid>,
}

/// Payment checker phones, with silent ones flagged.
#[utoipa::path(get, path = "/api/v1/payment-checker/devices", operation_id = "list_payment_checker_devices", tag = "finance", security(("bearer" = [])),
    params(DeviceQuery),
    responses((status = 200, body = [CheckerDeviceDto]), (status = 403, body = ErrorBody)))]
pub async fn list_devices(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<DeviceQuery>,
) -> Result<Json<Vec<CheckerDeviceDto>>, ApiError> {
    payment_checker::list_devices(&state.directory, &p, q.branch_id.map(BranchId::from_uuid))
        .await
        .map(|d| Json(d.into_iter().map(Into::into).collect()))
        .map_err(|e| ctx.err(e))
}

/// Proposes a company phone for a branch. The director approves it.
#[utoipa::path(post, path = "/api/v1/payment-checker/devices", operation_id = "propose_payment_checker_device", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = ProposeDeviceRequest,
    responses((status = 201, body = CheckerDeviceDto), (status = 403, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn propose_device(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<ProposeDeviceRequest>,
) -> Result<(StatusCode, Json<CheckerDeviceDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "payment_checker.device.propose", "", &req)?;
    payment_checker::propose_device(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        DeviceInput {
            branch: req.branch_id.map(BranchId::from_uuid),
            label: req.label,
            opens_at: req.opens_at,
            closes_at: req.closes_at,
        },
    )
    .await
    .map(|d| (StatusCode::CREATED, Json(d.into())))
    .map_err(|e| ctx.err(e))
}

/// Approves a proposed phone and shows its pairing code once.
#[utoipa::path(post, path = "/api/v1/payment-checker/devices/{device_id}/approve", operation_id = "approve_payment_checker_device", tag = "finance", security(("bearer" = [])),
    params(("device_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ApproveDeviceRequest,
    responses((status = 200, body = DeviceApprovalDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)))]
pub async fn approve_device(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ApproveDeviceRequest>,
) -> Result<Json<DeviceApprovalDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "payment_checker.device.approve",
        &id.to_string(),
        &req,
    )?;
    payment_checker::approve_device(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        PaymentCheckerDeviceId::from_uuid(id),
        req.expected_version,
    )
    .await
    .map(|a| Json(a.into()))
    .map_err(|e| ctx.err(e))
}

/// Cancels a phone at once: its token stops working.
#[utoipa::path(post, path = "/api/v1/payment-checker/devices/{device_id}/cancel", operation_id = "cancel_payment_checker_device", tag = "finance", security(("bearer" = [])),
    params(("device_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CancelDeviceRequest,
    responses((status = 200, body = CheckerDeviceDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn cancel_device(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CancelDeviceRequest>,
) -> Result<Json<CheckerDeviceDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "payment_checker.device.cancel",
        &id.to_string(),
        &req,
    )?;
    payment_checker::cancel_device(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        PaymentCheckerDeviceId::from_uuid(id),
        req.expected_version,
        req.reason,
    )
    .await
    .map(|d| Json(d.into()))
    .map_err(|e| ctx.err(e))
}

// ---------------------------------------------------------------------------------------
// Senders, patterns, not understood

/// Approved senders.
#[utoipa::path(get, path = "/api/v1/payment-checker/senders", operation_id = "list_payment_checker_senders", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = [SenderDto]), (status = 403, body = ErrorBody)))]
pub async fn list_senders(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<SenderDto>>, ApiError> {
    payment_checker::list_senders(&state.directory, &p)
        .await
        .map(|s| Json(s.into_iter().map(Into::into).collect()))
        .map_err(|e| ctx.err(e))
}

/// Adds a sender, or turns one on or off.
#[utoipa::path(put, path = "/api/v1/payment-checker/senders", operation_id = "write_payment_checker_sender", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = SenderRequest,
    responses((status = 200, body = [SenderDto]), (status = 403, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn write_sender(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<SenderRequest>,
) -> Result<Json<Vec<SenderDto>>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "payment_checker.sender.write", "", &req)?;
    payment_checker::write_sender(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &req.sender,
        req.active,
    )
    .await
    .map(|s| Json(s.into_iter().map(Into::into).collect()))
    .map_err(|e| ctx.err(e))
}

/// Receiving-message patterns.
#[utoipa::path(get, path = "/api/v1/payment-checker/patterns", operation_id = "list_payment_message_patterns", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = [MessagePatternDto]), (status = 403, body = ErrorBody)))]
pub async fn list_patterns(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<MessagePatternDto>>, ApiError> {
    payment_checker::list_patterns(&state.directory, &p)
        .await
        .map(|s| Json(s.into_iter().map(Into::into).collect()))
        .map_err(|e| ctx.err(e))
}

fn pattern_input(req: MessagePatternRequest) -> PatternInput {
    PatternInput {
        name: req.name,
        sender: req.sender,
        account_kind: req.account_kind,
        pattern: req.pattern,
        date_order: req.date_order,
        active: req.active,
        sample: req.sample,
    }
}

/// Adds a pattern; it must read the sample message given with it.
#[utoipa::path(post, path = "/api/v1/payment-checker/patterns", operation_id = "create_payment_message_pattern", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = MessagePatternRequest,
    responses((status = 201, body = MessagePatternDto), (status = 403, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn create_pattern(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<MessagePatternRequest>,
) -> Result<(StatusCode, Json<MessagePatternDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "payment_checker.pattern.create", "", &req)?;
    payment_checker::write_pattern(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        None,
        None,
        pattern_input(req),
    )
    .await
    .map(|m| (StatusCode::CREATED, Json(m.into())))
    .map_err(|e| ctx.err(e))
}

/// Changes a pattern; it must read the sample message given with it.
#[utoipa::path(put, path = "/api/v1/payment-checker/patterns/{pattern_id}", operation_id = "update_payment_message_pattern", tag = "finance", security(("bearer" = [])),
    params(("pattern_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = MessagePatternRequest,
    responses((status = 200, body = MessagePatternDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn update_pattern(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<MessagePatternRequest>,
) -> Result<Json<MessagePatternDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "payment_checker.pattern.update",
        &id.to_string(),
        &req,
    )?;
    let version = req.expected_version.ok_or_else(|| {
        ApiError::validation(&ctx, "expected_version", "is required to change a pattern")
    })?;
    payment_checker::write_pattern(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        Some(PaymentMessagePatternId::from_uuid(id)),
        Some(version),
        pattern_input(req),
    )
    .await
    .map(|m| Json(m.into()))
    .map_err(|e| ctx.err(e))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct UnreadQuery {
    /// Only those not dealt with yet; true when left out.
    pub open_only: Option<bool>,
}

/// Messages the phones could not read, balance removed.
#[utoipa::path(get, path = "/api/v1/payment-checker/unread", operation_id = "list_unread_payment_messages", tag = "finance", security(("bearer" = [])),
    params(UnreadQuery),
    responses((status = 200, body = [UnreadMessageDto]), (status = 403, body = ErrorBody)))]
pub async fn list_unread(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<UnreadQuery>,
) -> Result<Json<Vec<UnreadMessageDto>>, ApiError> {
    payment_checker::list_unread(&state.directory, &p, q.open_only.unwrap_or(true))
        .await
        .map(|s| Json(s.into_iter().map(Into::into).collect()))
        .map_err(|e| ctx.err(e))
}

/// Marks a message dealt with, saying what was done.
#[utoipa::path(post, path = "/api/v1/payment-checker/unread/{message_id}/resolve", operation_id = "resolve_unread_payment_message", tag = "finance", security(("bearer" = [])),
    params(("message_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ResolveUnreadRequest,
    responses((status = 200, body = UnreadMessageDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn resolve_unread(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ResolveUnreadRequest>,
) -> Result<Json<UnreadMessageDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "payment_checker.unread.resolve",
        &id.to_string(),
        &req,
    )?;
    payment_checker::resolve_unread(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        UnreadPaymentMessageId::from_uuid(id),
        req.note,
    )
    .await
    .map(|m| Json(m.into()))
    .map_err(|e| ctx.err(e))
}

// ---------------------------------------------------------------------------------------
// Receipts and the seller's check

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReceiptQuery {
    /// Required for sellers.
    pub branch_id: Option<Uuid>,
    pub status: Option<PaymentReceiptStatusDto>,
}

/// Money a branch's accounts received. Sellers never see the codes.
#[utoipa::path(get, path = "/api/v1/payment-receipts", operation_id = "list_payment_receipts", tag = "finance", security(("bearer" = [])),
    params(ReceiptQuery),
    responses((status = 200, body = [PaymentReceiptDto]), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn list_receipts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ReceiptQuery>,
) -> Result<Json<Vec<PaymentReceiptDto>>, ApiError> {
    payment_checker::list_receipts(
        &state.directory,
        &p,
        q.branch_id.map(BranchId::from_uuid),
        q.status.map(ReceiptStatus::from),
    )
    .await
    .map(|r| Json(r.into_iter().map(Into::into).collect()))
    .map_err(|e| ctx.err(e))
}

/// The seller's check: the customer's code (or their message) against what Medina received.
/// Every result answers 200 and says what to tell the customer; five wrong codes a day answer
/// 409 `CODES_STOPPED`.
#[utoipa::path(post, path = "/api/v1/payment-receipts/check-code", operation_id = "check_payment_code", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CheckCodeRequest,
    responses((status = 200, body = CodeCheckDto), (status = 403, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn check_code(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CheckCodeRequest>,
) -> Result<Json<CodeCheckDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "payment_checker.code.check", "", &req)?;
    payment_checker::check_code(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        CodeInput {
            branch: req.branch_id.map(BranchId::from_uuid),
            customer: req.customer_id.map(CustomerId::from_uuid),
            code: req.code,
            expected_amount: req.expected_amount,
        },
    )
    .await
    .map(|o| Json(o.into()))
    .map_err(|e| ctx.err(e))
}

/// Sellers stopped after five wrong codes today.
#[utoipa::path(get, path = "/api/v1/payment-checker/stopped-sellers", operation_id = "list_stopped_sellers", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = [StoppedSellerDto]), (status = 403, body = ErrorBody)))]
pub async fn stopped_sellers(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<StoppedSellerDto>>, ApiError> {
    payment_checker::stopped_sellers(&state.directory, &p)
        .await
        .map(|s| Json(s.into_iter().map(Into::into).collect()))
        .map_err(|e| ctx.err(e))
}

/// The head of branch lets a stopped seller try codes again.
#[utoipa::path(post, path = "/api/v1/payment-checker/stopped-sellers/clear", operation_id = "clear_stopped_seller", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = ClearStopRequest,
    responses((status = 204), (status = 403, body = ErrorBody), (status = 409, body = ErrorBody)))]
pub async fn clear_stop(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<ClearStopRequest>,
) -> Result<StatusCode, ApiError> {
    let key = idempotency_key(&headers, &ctx, "payment_checker.stop.clear", "", &req)?;
    payment_checker::clear_stop(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BranchId::from_uuid(req.branch_id),
        UserId::from_uuid(req.user_id),
    )
    .await
    .map(|()| StatusCode::NO_CONTENT)
    .map_err(|e| ctx.err(e))
}

// ---------------------------------------------------------------------------------------
// Confirmed money

/// A customer's money on account: available, held and waiting for confirmation (4.1).
#[utoipa::path(get, path = "/api/v1/customers/{customer_id}/money", operation_id = "get_customer_money", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    responses((status = 200, body = CustomerMoneyDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn customer_money(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CustomerMoneyDto>, ApiError> {
    payment_checker::customer_money(&state.directory, &p, CustomerId::from_uuid(id))
        .await
        .map(|m| Json(m.into()))
        .map_err(|e| ctx.err(e))
}

/// Marks a payment checked by hand, after seeing it in Medina's own account (4.5).
#[utoipa::path(post, path = "/api/v1/customer-payments/{payment_id}/hand-check", operation_id = "hand_check_customer_payment", tag = "finance", security(("bearer" = [])),
    params(("payment_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = HandCheckRequest,
    responses((status = 200, body = CustomerMoneyDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn hand_check(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<HandCheckRequest>,
) -> Result<Json<CustomerMoneyDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "customer_payment.hand_check",
        &id.to_string(),
        &req,
    )?;
    payment_checker::check_by_hand(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        CustomerPaymentId::from_uuid(id),
        req.note,
    )
    .await
    .map(|m| Json(m.into()))
    .map_err(|e| ctx.err(e))
}

// ---------------------------------------------------------------------------------------
// The phone

/// The phone trades the director's pairing code for its own token.
#[utoipa::path(post, path = "/api/v1/payment-checker/phone/pair", operation_id = "pair_payment_checker_phone", tag = "payment-checker-phone",
    request_body = PairPhoneRequest,
    responses((status = 200, body = PairedPhoneDto), (status = 401, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn pair_phone(
    State(state): State<AppState>,
    ctx: RequestContext,
    ApiJson(req): ApiJson<PairPhoneRequest>,
) -> Result<Json<PairedPhoneDto>, ApiError> {
    payment_checker::pair_device(
        &state.directory,
        &req.pairing_code,
        req.app_version.as_deref(),
    )
    .await
    .map(|p| {
        Json(PairedPhoneDto {
            token: p.token,
            config: p.config.into(),
        })
    })
    .map_err(|e| ctx.err(e))
}

/// The phone checks in and learns its senders and patterns.
#[utoipa::path(post, path = "/api/v1/payment-checker/phone/heartbeat", operation_id = "payment_checker_heartbeat", tag = "payment-checker-phone", security(("device" = [])),
    responses((status = 200, body = PhoneConfigDto), (status = 401, body = ErrorBody)))]
pub async fn heartbeat(
    State(state): State<AppState>,
    ctx: RequestContext,
    DeviceAuth(session): DeviceAuth,
) -> Result<Json<PhoneConfigDto>, ApiError> {
    payment_checker::heartbeat(&state.directory, &session)
        .await
        .map(|c| Json(c.into()))
        .map_err(|e| ctx.err(e))
}

/// The phone sends messages from approved senders. The same message id twice makes one
/// record; another sender's message is refused and not kept.
#[utoipa::path(post, path = "/api/v1/payment-checker/phone/messages", operation_id = "payment_checker_messages", tag = "payment-checker-phone", security(("device" = [])),
    request_body = PhoneMessagesRequest,
    responses((status = 200, body = [PhoneMessageResultDto]), (status = 401, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn phone_messages(
    State(state): State<AppState>,
    ctx: RequestContext,
    DeviceAuth(session): DeviceAuth,
    ApiJson(req): ApiJson<PhoneMessagesRequest>,
) -> Result<Json<Vec<PhoneMessageResultDto>>, ApiError> {
    let messages = req
        .messages
        .into_iter()
        .map(|m| MessageInput {
            client_message_id: m.client_message_id,
            sender: m.sender,
            text: m.text,
            received_at: m.received_at,
        })
        .collect();
    payment_checker::receive_messages(&state.directory, &session, messages)
        .await
        .map(|r| Json(r.into_iter().map(Into::into).collect()))
        .map_err(|e| ctx.err(e))
}
