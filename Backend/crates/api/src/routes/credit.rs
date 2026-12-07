//! Customer credit routes (plan `sales-customers`, phase 2; BD-48, BD-51): credit limit
//! requests and their approval, balances by hand or from a file, and credit control.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::context::Page;
use medina_application::credit::{self, BalanceInput};
use medina_application::ports::credit::{CreditControlFilter, LimitDecision, LimitRequestFilter};
use medina_domain::shared::ids::{
    BalanceUploadRunId, BranchId, CreditLimitRequestId, CustomerId, CustomerImportRunId,
};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::credit::{
    BalanceUploadDto, BalanceUploadPage, CreditControlPage, CreditLimitDecisionRequest,
    CreditLimitRequestCreate, CreditLimitRequestDto, CreditLimitRequestPage,
    CreditLimitRequestQuery, CustomerBalanceDto, CustomerBalancePage, CustomerBalanceRequest,
    ImportLimitsDto,
};
use crate::dto::customers::CustomerStatusDto;
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// Asks for a customer's credit limit to change; a director approves it (never the
/// requester). One open request per customer. Requires `customers.credit.manage` and an
/// `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/customers/{customer_id}/credit-limit-requests", operation_id = "request_credit_limit", tag = "credit", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CreditLimitRequestCreate,
    responses(
        (status = 201, body = CreditLimitRequestDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "LIMIT_REQUEST_OPEN (decide or withdraw the open one first) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `requested_limit` (not an amount, or the current limit) or `reason`"),
    ))]
pub async fn request_limit(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CreditLimitRequestCreate>,
) -> Result<(StatusCode, Json<CreditLimitRequestDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "customers.credit.request",
        &id.to_string(),
        &req,
    )?;
    let request = credit::request_limit(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        Some(key),
        CustomerId::from_uuid(id),
        &req.requested_limit,
        &req.reason,
        None,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(request.into())))
}

/// Credit limit requests, newest first. Requires `customers.credit.manage` or
/// `customers.credit.approve`.
#[utoipa::path(get, path = "/api/v1/credit-limit-requests", operation_id = "list_credit_limit_requests", tag = "credit", security(("bearer" = [])),
    params(CreditLimitRequestQuery),
    responses(
        (status = 200, body = CreditLimitRequestPage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_limit_requests(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<CreditLimitRequestQuery>,
) -> Result<Json<CreditLimitRequestPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = LimitRequestFilter {
        status: q.status.map(Into::into),
        customer: q.customer_id.map(CustomerId::from_uuid),
    };
    let result = credit::list_limit_requests(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(CreditLimitRequestPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// One credit limit request. Requires `customers.credit.manage` or
/// `customers.credit.approve`.
#[utoipa::path(get, path = "/api/v1/credit-limit-requests/{request_id}", operation_id = "get_credit_limit_request", tag = "credit", security(("bearer" = [])),
    params(("request_id" = Uuid, Path)),
    responses(
        (status = 200, body = CreditLimitRequestDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_limit_request(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CreditLimitRequestDto>, ApiError> {
    let request =
        credit::get_limit_request(&state.directory, &p, CreditLimitRequestId::from_uuid(id))
            .await
            .map_err(|e| ctx.err(e))?;
    Ok(Json(request.into()))
}

async fn decide(
    state: AppState,
    ctx: RequestContext,
    p: medina_application::identity::Principal,
    id: Uuid,
    req: CreditLimitDecisionRequest,
    decision: LimitDecision,
) -> Result<Json<CreditLimitRequestDto>, ApiError> {
    let request = credit::decide_limit(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        CreditLimitRequestId::from_uuid(id),
        req.expected_version,
        decision,
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(request.into()))
}

/// Approves an open request: the customer's credit limit becomes the requested one at once.
/// Requires `customers.credit.approve`; the requester cannot approve their own request.
#[utoipa::path(post, path = "/api/v1/credit-limit-requests/{request_id}/approve", operation_id = "approve_credit_limit_request", tag = "credit", security(("bearer" = [])),
    params(("request_id" = Uuid, Path)),
    request_body = CreditLimitDecisionRequest,
    responses(
        (status = 200, body = CreditLimitRequestDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE (already decided)"),
    ))]
pub async fn approve_limit(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CreditLimitDecisionRequest>,
) -> Result<Json<CreditLimitRequestDto>, ApiError> {
    decide(state, ctx, p, id, req, LimitDecision::Approve).await
}

/// Rejects an open request, with a comment. Requires `customers.credit.approve`; never the
/// requester.
#[utoipa::path(post, path = "/api/v1/credit-limit-requests/{request_id}/reject", operation_id = "reject_credit_limit_request", tag = "credit", security(("bearer" = [])),
    params(("request_id" = Uuid, Path)),
    request_body = CreditLimitDecisionRequest,
    responses(
        (status = 200, body = CreditLimitRequestDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE (already decided)"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `comment` missing"),
    ))]
pub async fn reject_limit(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CreditLimitDecisionRequest>,
) -> Result<Json<CreditLimitRequestDto>, ApiError> {
    decide(state, ctx, p, id, req, LimitDecision::Reject).await
}

/// Withdraws an open request. Only its requester, with `customers.credit.manage`.
#[utoipa::path(post, path = "/api/v1/credit-limit-requests/{request_id}/withdraw", operation_id = "withdraw_credit_limit_request", tag = "credit", security(("bearer" = [])),
    params(("request_id" = Uuid, Path)),
    request_body = CreditLimitDecisionRequest,
    responses(
        (status = 200, body = CreditLimitRequestDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, also for anyone but the requester"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE (already decided)"),
    ))]
pub async fn withdraw_limit(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CreditLimitDecisionRequest>,
) -> Result<Json<CreditLimitRequestDto>, ApiError> {
    decide(state, ctx, p, id, req, LimitDecision::Withdraw).await
}

fn balance_input(
    ctx: &RequestContext,
    req: &CustomerBalanceRequest,
) -> Result<BalanceInput, ApiError> {
    let as_of = credit::parse_date(&req.as_of).ok_or_else(|| {
        ApiError::validation(
            ctx,
            "as_of",
            "must be a date such as 2026-12-01 or 01/12/2026",
        )
    })?;
    Ok(BalanceInput {
        as_of: Some(as_of),
        balance: req.balance.clone(),
        not_due: req.not_due.clone(),
        days_1_30: req.days_1_30.clone(),
        days_31_60: req.days_31_60.clone(),
        days_61_90: req.days_61_90.clone(),
        days_90_plus: req.days_90_plus.clone(),
        note: req.note.clone(),
    })
}

/// Records a customer's balance as finance knows it, split by age. Balances are never edited:
/// a new one replaces the one in force (latest `as_of`, then latest recorded). Requires
/// `customers.credit.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/customers/{customer_id}/balances", operation_id = "record_customer_balance", tag = "credit", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CustomerBalanceRequest,
    responses(
        (status = 201, body = CustomerBalanceDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: an amount, `as_of` (in the future) or `balance` (not the sum of the bands)"),
    ))]
pub async fn record_balance(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CustomerBalanceRequest>,
) -> Result<(StatusCode, Json<CustomerBalanceDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "customers.balance.record",
        &id.to_string(),
        &req,
    )?;
    let input = balance_input(&ctx, &req)?;
    let balance = credit::record_balance(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        CustomerId::from_uuid(id),
        &input,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(balance.into())))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// A customer's balances, the one in force first. Requires `customers.credit.manage` or
/// `customers.credit.approve`.
#[utoipa::path(get, path = "/api/v1/customers/{customer_id}/balances", operation_id = "list_customer_balances", tag = "credit", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), PageQuery),
    responses(
        (status = 200, body = CustomerBalancePage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_balances(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<PageQuery>,
) -> Result<Json<CustomerBalancePage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = credit::list_balances(&state.directory, &p, CustomerId::from_uuid(id), page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(CustomerBalancePage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CreditControlQuery {
    /// Home branch.
    pub branch_id: Option<Uuid>,
    pub status: Option<CustomerStatusDto>,
    /// Latest balance above the credit limit.
    pub over_limit: Option<bool>,
    /// Something more than 30 days past due.
    pub overdue_30_plus: Option<bool>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// Credit control: every customer by name with limit, balance, age bands and any open limit
/// request. Requires `customers.credit.manage` or `customers.credit.approve`.
#[utoipa::path(get, path = "/api/v1/customers/credit", operation_id = "credit_control", tag = "credit", security(("bearer" = [])),
    params(CreditControlQuery),
    responses(
        (status = 200, body = CreditControlPage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn credit_control(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<CreditControlQuery>,
) -> Result<Json<CreditControlPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = CreditControlFilter {
        home_branch: q.branch_id.map(BranchId::from_uuid),
        status: q.status.map(Into::into),
        over_limit: q.over_limit.unwrap_or(false),
        overdue_30_plus: q.overdue_30_plus.unwrap_or(false),
    };
    let result = credit::credit_control(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(CreditControlPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BalanceUploadQuery {
    /// The file's name: `.xlsx`, `.xls` or `.csv` decides how it is read.
    #[param(example = "balances-2026-12-01.xlsx")]
    pub file_name: String,
}

/// Reads a balance file (the body: .xlsx, .xls or UTF-8 .csv, up to 10 MiB and 5,000 rows)
/// and checks every row: the customer by code or legacy code, the amounts, the bands adding
/// up, the date (blank: today). Nothing is recorded until the upload is applied. Requires
/// `customers.credit.manage`.
#[utoipa::path(post, path = "/api/v1/balance-uploads", operation_id = "check_balance_upload", tag = "credit", security(("bearer" = [])),
    params(BalanceUploadQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, body = BalanceUploadDto),
        (status = 403, body = ErrorBody),
        (status = 413, body = ErrorBody, description = "Over 10 MiB"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `file_name`, `file`, or `columns.customer_code` / `columns.balance` when the column is missing"),
    ))]
pub async fn check_upload(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<BalanceUploadQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<(StatusCode, Json<BalanceUploadDto>), ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 10 MiB, or could not be read",
            &ctx,
        )
    })?;
    let run = credit::check_upload(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        &q.file_name,
        &body,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(run.into())))
}

/// Balance uploads, newest first, without rows. Requires `customers.credit.manage` or
/// `customers.credit.approve`.
#[utoipa::path(get, path = "/api/v1/balance-uploads", operation_id = "list_balance_uploads", tag = "credit", security(("bearer" = [])),
    params(PageQuery),
    responses(
        (status = 200, body = BalanceUploadPage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_uploads(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PageQuery>,
) -> Result<Json<BalanceUploadPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = credit::list_uploads(&state.directory, &p, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(BalanceUploadPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// One balance upload with every row.
#[utoipa::path(get, path = "/api/v1/balance-uploads/{upload_id}", operation_id = "get_balance_upload", tag = "credit", security(("bearer" = [])),
    params(("upload_id" = Uuid, Path)),
    responses(
        (status = 200, body = BalanceUploadDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_upload(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<BalanceUploadDto>, ApiError> {
    let run = credit::get_upload(&state.directory, &p, BalanceUploadRunId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

/// Records the ok rows of a checked upload as balances, in one transaction. A file is
/// applied once: another upload of the same file is refused. Applying an applied upload
/// returns it unchanged. Requires `customers.credit.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/balance-uploads/{upload_id}/apply", operation_id = "apply_balance_upload", tag = "credit", security(("bearer" = [])),
    params(("upload_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    responses(
        (status = 200, body = BalanceUploadDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "FILE_ALREADY_IMPORTED (another upload of the same file was applied) or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn apply_upload(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<BalanceUploadDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "customers.balance_upload.apply",
        &id.to_string(),
        &(),
    )?;
    let run = credit::apply_upload(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BalanceUploadRunId::from_uuid(id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

/// A CSV with the columns a balance upload reads and one synthetic example row. Requires
/// `customers.credit.manage`.
#[utoipa::path(get, path = "/api/v1/balance-uploads/template", operation_id = "balance_upload_template", tag = "credit", security(("bearer" = [])),
    responses(
        (status = 200, description = "The template (.csv)", content_type = "text/csv", body = Vec<u8>),
        (status = 403, body = ErrorBody),
    ))]
pub async fn upload_template(
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<impl IntoResponse, ApiError> {
    let bytes = credit::upload_template(&p).map_err(|e| ctx.err(e))?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"balance-upload-template.csv\"",
            ),
        ],
        bytes,
    ))
}

/// Raises a credit limit request for each customer an applied import created whose row had a
/// credit limit, unless the customer already has a limit or an open request (so running it
/// again raises nothing new). A director approves each. Requires `customers.credit.manage`.
#[utoipa::path(post, path = "/api/v1/customer-imports/{import_id}/limit-requests", operation_id = "raise_import_limit_requests", tag = "credit", security(("bearer" = [])),
    params(("import_id" = Uuid, Path)),
    responses(
        (status = 200, body = ImportLimitsDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE: the import is not applied"),
    ))]
pub async fn raise_import_limits(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ImportLimitsDto>, ApiError> {
    let limits = credit::raise_import_limits(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        CustomerImportRunId::from_uuid(id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(limits.into()))
}
