//! Refunds to customers (plan `finance-revision` section 8, F6; ADR 0024). Asking:
//! `finance.refund.request` at the branch that received the money. Preparing and sending:
//! `finance.manage`; cash is handed over by `finance.counter` at the branch. Approving:
//! `finance.approve`, never who asked or prepared; a small cash refund
//! `finance.refund.approve_cash` at the branch, up to the limit in credit control settings.
//! Commands take an `Idempotency-Key`; steps take the `expected_version`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::ports::refunds::RefundFilter;
use medina_application::refunds::{self, AccountInput, RefundInput, SentInput};
use medina_domain::shared::ids::{CustomerId, FinanceJournalId, StatementLineId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::refunds::{
    AddRefundAccountRequest, ApproveRefundRequest, CheckRefundAccountRequest, CreateRefundRequest,
    MatchRefundLineRequest, PrepareRefundRequest, RefundAccountDto, RefundDto, RefundOptionsDto,
    RefundOptionsQuery, RefundPage, RefundQuery, RefundReasonRequest, ReturnRefundRequest,
    SendRefundRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// Refunds, newest first: finance sees every branch's, others their own branches'.
#[utoipa::path(get, path = "/api/v1/finance/refunds", operation_id = "list_refunds", tag = "finance", security(("bearer" = [])),
    params(RefundQuery),
    responses((status = 200, body = RefundPage), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<RefundQuery>,
) -> Result<Json<RefundPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = refunds::list(&state.directory, &p, RefundFilter::from(&q), page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(RefundPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// What can be refunded to a customer: each payment or credit with money left, the unpaid
/// invoices it could go on instead, and the customer's saved numbers and accounts.
#[utoipa::path(get, path = "/api/v1/finance/refunds/options", operation_id = "refund_options", tag = "finance", security(("bearer" = [])),
    params(RefundOptionsQuery),
    responses((status = 200, body = RefundOptionsDto), (status = 403, body = ErrorBody)))]
pub async fn options(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<RefundOptionsQuery>,
) -> Result<Json<RefundOptionsDto>, ApiError> {
    let o = refunds::options(&state.directory, &p, CustomerId::from_uuid(q.customer_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(o.into()))
}

#[utoipa::path(get, path = "/api/v1/finance/refunds/{id}", operation_id = "get_refund", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path)),
    responses((status = 200, body = RefundDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_one(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<RefundDto>, ApiError> {
    let r = refunds::get(&state.directory, &p, id)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Asks for a refund of one payment's money. Only confirmed money that is not held can be
/// asked for; it is set aside from now on. Nothing is posted until it is sent.
#[utoipa::path(post, path = "/api/v1/finance/refunds", operation_id = "create_refund", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CreateRefundRequest,
    responses(
        (status = 201, body = RefundDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NOT_CONFIRMED, BALANCE_HELD, NOT_REFUNDABLE (more than is left), BALANCE_TAKEN or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `source_line_id`, `amount`, `reason`, `refund_account_id`, `method_reason` (not the way the customer paid) or `unpaid_reason` (unpaid invoices)"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreateRefundRequest>,
) -> Result<(StatusCode, Json<RefundDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.refund.create", "", &req)?;
    let r = refunds::request(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        RefundInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(r.into())))
}

/// Finance prepares it: the checked number or account it goes to, and the branch account it
/// leaves from. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/refunds/{id}/prepare", operation_id = "prepare_refund", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = PrepareRefundRequest,
    responses(
        (status = 200, body = RefundDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, ACCOUNT_NOT_CHECKED or NO_BRANCH_ACCOUNT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `refund_account_id`, `journal_id` or `note`"),
    ))]
pub async fn prepare(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PrepareRefundRequest>,
) -> Result<Json<RefundDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund.prepare",
        &id.to_string(),
        &req,
    )?;
    let r = refunds::prepare(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        req.refund_account_id,
        req.journal_id.map(FinanceJournalId::from_uuid),
        req.note.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Approves a prepared refund (`finance.approve`), or a small cash one just asked for
/// (`finance.refund.approve_cash` at its branch). Never who asked or prepared: `SELF_APPROVAL`.
#[utoipa::path(post, path = "/api/v1/finance/refunds/{id}/approve", operation_id = "approve_refund", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ApproveRefundRequest,
    responses(
        (status = 200, body = RefundDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, ACCOUNT_NOT_CHECKED or OVER_CASH_LIMIT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `note`"),
    ))]
pub async fn approve(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ApproveRefundRequest>,
) -> Result<Json<RefundDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund.approve",
        &id.to_string(),
        &req,
    )?;
    let r = refunds::approve(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        req.note.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Refuses it with a reason before it is sent: the money is available again. Finance, the
/// director, or the head of branch for a small cash refund.
#[utoipa::path(post, path = "/api/v1/finance/refunds/{id}/reject", operation_id = "reject_refund", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = RefundReasonRequest,
    responses(
        (status = 200, body = RefundDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn reject(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<RefundReasonRequest>,
) -> Result<Json<RefundDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund.reject",
        &id.to_string(),
        &req,
    )?;
    let r = refunds::reject(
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
    Ok(Json(r.into()))
}

/// Who asked takes it back, before it is sent.
#[utoipa::path(post, path = "/api/v1/finance/refunds/{id}/withdraw", operation_id = "withdraw_refund", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = RefundReasonRequest,
    responses(
        (status = 200, body = RefundDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn withdraw(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<RefundReasonRequest>,
) -> Result<Json<RefundDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund.withdraw",
        &id.to_string(),
        &req,
    )?;
    let r = refunds::withdraw(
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
    Ok(Json(r.into()))
}

/// Records that an approved refund was sent (`finance.manage`, with the M-Pesa code or bank
/// reference), or handed over in cash (`finance.counter` at the branch, today). Posts Dr 1100
/// Receivables and any charge, Cr the account, matched to the original payment.
#[utoipa::path(post, path = "/api/v1/finance/refunds/{id}/send", operation_id = "send_refund", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = SendRefundRequest,
    responses(
        (status = 200, body = RefundDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, REFERENCE_USED, ACCOUNT_NOT_CHECKED, DAY_CLOSED or PERIOD_CLOSED"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reference`, `day`, `charge` or `received_by`"),
    ))]
pub async fn send(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<SendRefundRequest>,
) -> Result<Json<RefundDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.refund.send", &id.to_string(), &req)?;
    let r = refunds::pay(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        &SentInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Records that a sent refund failed or came back: its entry is reversed and the money is the
/// customer's balance again. Requires `finance.manage` and a reason.
#[utoipa::path(post, path = "/api/v1/finance/refunds/{id}/return", operation_id = "return_refund", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReturnRefundRequest,
    responses(
        (status = 200, body = RefundDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, REFUND_ON_STATEMENT, DAY_CLOSED or PERIOD_CLOSED"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `day` or `reason`"),
    ))]
pub async fn give_back(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ReturnRefundRequest>,
) -> Result<Json<RefundDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund.return",
        &id.to_string(),
        &req,
    )?;
    let r = refunds::give_back(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        req.day.as_deref(),
        Some(&req.reason),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Confirms the statement line that shows it leaving. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/refunds/{id}/match", operation_id = "match_refund_line", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = MatchRefundLineRequest,
    responses(
        (status = 200, body = RefundDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or LINE_DOES_NOT_FIT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `line_id`"),
    ))]
pub async fn match_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<MatchRefundLineRequest>,
) -> Result<Json<RefundDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund.match",
        &id.to_string(),
        &req,
    )?;
    let r = refunds::match_line(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        StatementLineId::from_uuid(req.line_id),
        req.line_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Undoes a wrong statement match with a reason. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/refunds/{id}/unmatch", operation_id = "unmatch_refund_line", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = RefundReasonRequest,
    responses(
        (status = 200, body = RefundDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn unmatch_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<RefundReasonRequest>,
) -> Result<Json<RefundDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund.unmatch",
        &id.to_string(),
        &req,
    )?;
    let r = refunds::unmatch_line(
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
    Ok(Json(r.into()))
}

/// The customer's saved numbers and accounts for refunds: in use first, then retired.
#[utoipa::path(get, path = "/api/v1/customers/{customer_id}/refund-accounts", operation_id = "list_refund_accounts", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    responses((status = 200, body = [RefundAccountDto]), (status = 403, body = ErrorBody)))]
pub async fn accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Vec<RefundAccountDto>>, ApiError> {
    let list = refunds::accounts(&state.directory, &p, CustomerId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(list.into_iter().map(Into::into).collect()))
}

/// Saves a number or account of the customer's. Refunds go to it once someone else checked it.
/// Requires `finance.refund.request`.
#[utoipa::path(post, path = "/api/v1/customers/{customer_id}/refund-accounts", operation_id = "add_refund_account", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = AddRefundAccountRequest,
    responses(
        (status = 201, body = RefundAccountDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "ACCOUNT_SAVED (already) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `kind`, `number`, `bank_name` or `holder_name`"),
    ))]
pub async fn add_account(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<AddRefundAccountRequest>,
) -> Result<(StatusCode, Json<RefundAccountDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund_account.add",
        &id.to_string(),
        &req,
    )?;
    let a = refunds::add_account(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        CustomerId::from_uuid(id),
        &AccountInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(a.into())))
}

/// Confirms a saved number or account with the customer, saying how. `finance.manage` or
/// `finance.approve`, never who saved it: `SELF_APPROVAL`.
#[utoipa::path(post, path = "/api/v1/finance/refund-accounts/{id}/check", operation_id = "check_refund_account", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CheckRefundAccountRequest,
    responses(
        (status = 200, body = RefundAccountDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `note`"),
    ))]
pub async fn check_account(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CheckRefundAccountRequest>,
) -> Result<Json<RefundAccountDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund_account.check",
        &id.to_string(),
        &req,
    )?;
    let r = refunds::check_account_with_customer(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        Some(&req.note),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Stops using a number or account, with a reason. `finance.manage`, or who saved it.
#[utoipa::path(post, path = "/api/v1/finance/refund-accounts/{id}/retire", operation_id = "retire_refund_account", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = RefundReasonRequest,
    responses(
        (status = 200, body = RefundAccountDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn retire_account(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<RefundReasonRequest>,
) -> Result<Json<RefundAccountDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.refund_account.retire",
        &id.to_string(),
        &req,
    )?;
    let r = refunds::retire_account(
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
    Ok(Json(r.into()))
}
