//! Customer payment routes (plan `finance` phase 5.2; designs F5, F5s, F5c, F6; ADR 0017).
//! Finance records, re-allocates and reverses (`finance.manage`) and reads every payment
//! (`finance.read`); counter staff record and read payments at their branches
//! (`finance.counter`).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::customer_payments::{self, PaymentInput};
use medina_application::ports::customer_payments::PaymentFilter;
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, FinanceJournalId, FinanceLineId,
};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::customer_payments::{
    CustomerOpenDto, CustomerPaymentCreate, CustomerPaymentDto, CustomerPaymentPage,
    CustomerPaymentQuery, CustomerPaymentReferenceQuery, PaymentAllocationRequest,
    PaymentReallocateRequest, PaymentReverseRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::routes::finance::iso_date;

fn lines(
    allocations: Option<Vec<PaymentAllocationRequest>>,
) -> Option<Vec<(FinanceLineId, String)>> {
    allocations.map(|a| {
        a.into_iter()
            .map(|a| (FinanceLineId::from_uuid(a.line_id), a.amount))
            .collect()
    })
}

/// Payments, newest recorded first, without matches. Finance reads all (`finance.read`);
/// counter staff those of their branches (`finance.counter`).
#[utoipa::path(get, path = "/api/v1/finance/payments", operation_id = "list_customer_payments", tag = "finance", security(("bearer" = [])),
    params(CustomerPaymentQuery),
    responses(
        (status = 200, body = CustomerPaymentPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `from` or `to`"),
    ))]
pub async fn list_payments(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<CustomerPaymentQuery>,
) -> Result<Json<CustomerPaymentPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let from = q
        .from
        .as_deref()
        .map(|d| iso_date(&ctx, "from", d))
        .transpose()?;
    let to =
        q.to.as_deref()
            .map(|d| iso_date(&ctx, "to", d))
            .transpose()?;
    let filter = PaymentFilter {
        search: q.search,
        method: q.method.map(Into::into),
        status: q.status.map(Into::into),
        customer: q.customer_id.map(CustomerId::from_uuid),
        branch: q.branch_id.map(BranchId::from_uuid),
        from,
        to,
        within: None,
    };
    let result = customer_payments::list_payments(&state.directory, &p, filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(CustomerPaymentPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Records a payment from a customer and allocates it: to the invoices given, else oldest
/// first; the rest stays on account. Posts one entry: the journal's money account debited, VAT
/// withheld debited for a withholding certificate, Receivables credited for the customer.
/// Numbered RCP-<year>-<n>. A reference recorded before is refused unless `confirm_duplicate`.
/// Requires `finance.manage`, or with `at_counter` `finance.counter` at the branch (today, no
/// certificate, oldest first); and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/payments", operation_id = "record_customer_payment", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CustomerPaymentCreate,
    responses(
        (status = 201, body = CustomerPaymentDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "DUPLICATE_REFERENCE, PAYMENT_ACCOUNTS, MATCH_TOO_LARGE (an invoice was paid meanwhile), PERIOD_CLOSED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `customer_id`, `branch_id`, `journal_id`, `method`, `date`, `amount`, `reference`, `cheque_bank`, `withholding_*`, `allocations…`"),
    ))]
pub async fn record_payment(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CustomerPaymentCreate>,
) -> Result<(StatusCode, Json<CustomerPaymentDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.customer_payment.record", "", &req)?;
    let input = PaymentInput {
        customer: req.customer_id.map(CustomerId::from_uuid),
        branch: req.branch_id.map(BranchId::from_uuid),
        journal: req.journal_id.map(FinanceJournalId::from_uuid),
        method: req.method,
        date: req.date,
        amount: req.amount,
        reference: req.reference,
        paid_by: req.paid_by,
        cheque_bank: req.cheque_bank,
        cheque_date: req.cheque_date,
        withholding_number: req.withholding_number,
        withholding_date: req.withholding_date,
        withholding_amount: req.withholding_amount,
        note: req.note,
        allocations: lines(req.allocations),
        at_counter: req.at_counter,
        confirm_duplicate: req.confirm_duplicate,
        statement_line: None,
        by_code: false,
        for_order: false,
    };
    let payment =
        customer_payments::record_payment(&state.directory, &p, ctx.request_id.clone(), key, input)
            .await
            .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(payment.into())))
}

/// Payments recorded with a reference, newest first: the duplicate warning. Counter staff see
/// those of their branches.
#[utoipa::path(get, path = "/api/v1/finance/payments/by-reference", operation_id = "customer_payments_by_reference", tag = "finance", security(("bearer" = [])),
    params(CustomerPaymentReferenceQuery),
    responses(
        (status = 200, body = Vec<CustomerPaymentDto>),
        (status = 403, body = ErrorBody),
    ))]
pub async fn by_reference(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<CustomerPaymentReferenceQuery>,
) -> Result<Json<Vec<CustomerPaymentDto>>, ApiError> {
    let found = customer_payments::with_reference(&state.directory, &p, &q.reference)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

/// One payment with the invoices it is matched to.
#[utoipa::path(get, path = "/api/v1/finance/payments/{payment_id}", operation_id = "get_customer_payment", tag = "finance", security(("bearer" = [])),
    params(("payment_id" = Uuid, Path)),
    responses(
        (status = 200, body = CustomerPaymentDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_payment(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CustomerPaymentDto>, ApiError> {
    let payment =
        customer_payments::get_payment(&state.directory, &p, CustomerPaymentId::from_uuid(id))
            .await
            .map_err(|e| ctx.err(e))?;
    Ok(Json(payment.into()))
}

/// Re-allocates a payment: its matches are undone and it is matched again, to the invoices
/// given or oldest first. Requires `finance.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/payments/{payment_id}/reallocate", operation_id = "reallocate_customer_payment", tag = "finance", security(("bearer" = [])),
    params(("payment_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = PaymentReallocateRequest,
    responses(
        (status = 200, body = CustomerPaymentDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (reversed), MATCH_TOO_LARGE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `allocations…` or `reason`"),
    ))]
pub async fn reallocate(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PaymentReallocateRequest>,
) -> Result<Json<CustomerPaymentDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.customer_payment.reallocate",
        &id.to_string(),
        &req,
    )?;
    let payment = customer_payments::reallocate(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        CustomerPaymentId::from_uuid(id),
        req.expected_version,
        lines(req.allocations),
        req.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(payment.into()))
}

/// Reverses a payment with a reason and why (`kind`: `bounced` or `entered_in_error`; required
/// for a cheque, since only a bounce counts for the bounced-cheque credit rule): its matches are
/// undone, so the invoices owe again, and the mirror entry is posted on `date`. Money of the
/// payment held for orders is released only with `release_holds` (else `PAYMENT_HAS_HOLDS`,
/// naming the orders). Requires `finance.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/payments/{payment_id}/reverse", operation_id = "reverse_customer_payment", tag = "finance", security(("bearer" = [])),
    params(("payment_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = PaymentReverseRequest,
    responses(
        (status = 200, body = CustomerPaymentDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (reversed), PAYMENT_HAS_HOLDS, PERIOD_CLOSED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`, `date` or `kind`"),
    ))]
pub async fn reverse(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PaymentReverseRequest>,
) -> Result<Json<CustomerPaymentDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.customer_payment.reverse",
        &id.to_string(),
        &req,
    )?;
    let payment = customer_payments::reverse_payment(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        CustomerPaymentId::from_uuid(id),
        req.expected_version,
        req.date.as_deref(),
        req.reason.as_deref(),
        req.kind.as_deref(),
        req.release_holds,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(payment.into()))
}

/// What a customer owes, oldest first (due date, then date), and has paid on account: what a
/// payment is allocated to. Requires `finance.read` or `finance.counter`.
#[utoipa::path(get, path = "/api/v1/finance/customers/{customer_id}/open-invoices", operation_id = "customer_open_invoices", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    responses(
        (status = 200, body = CustomerOpenDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn open_invoices(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CustomerOpenDto>, ApiError> {
    let open = customer_payments::customer_open(&state.directory, &p, CustomerId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(open.into()))
}
