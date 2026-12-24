//! Sales invoice routes (plan `finance` phase 7.4; designs F1–F3; gate Q1). Reading needs
//! `finance.read`, `finance.manage` or `finance.approve`; generating, issuing (one or in bulk)
//! and cancelling drafts need `finance.manage`. Every command takes an `Idempotency-Key`;
//! issue and cancel take the `expected_version` last read.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::context::Page;
use medina_application::invoicing;
use medina_application::ports::invoicing::{InvoiceFilter, ReadyFilter};
use medina_domain::shared::ids::{BranchId, CustomerId, SalesInvoiceId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::invoices::{
    BulkIssueDto, BulkIssueRequest, BulkIssueResultDto, CancelInvoiceRequest,
    GenerateInvoicesRequest, GeneratedInvoicesDto, InvoiceDto, InvoicePage, InvoiceQuery,
    IssueInvoiceRequest, ReadyDeliveryDto, ReadyQuery,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::invoice_pdf;
use crate::routes::finance::iso_date;

fn date(
    ctx: &RequestContext,
    field: &str,
    raw: Option<&str>,
) -> Result<Option<time::Date>, ApiError> {
    raw.map(|d| iso_date(ctx, field, d)).transpose()
}

async fn document(
    state: &AppState,
    ctx: &RequestContext,
    p: &medina_application::identity::Principal,
    id: Uuid,
) -> Result<InvoiceDto, ApiError> {
    invoicing::invoice_document(&state.directory, p, SalesInvoiceId::from_uuid(id))
        .await
        .map(Into::into)
        .map_err(|e| ctx.err(e))
}

/// Invoices, newest first, filtered by status, customer, site and invoice dates, or searched
/// by INV number, SO number or customer. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/invoices", operation_id = "list_sales_invoices", tag = "finance", security(("bearer" = [])),
    params(InvoiceQuery),
    responses(
        (status = 200, body = InvoicePage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `from`, `to` or `limit`"),
    ))]
pub async fn list_invoices(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<InvoiceQuery>,
) -> Result<Json<InvoicePage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = InvoiceFilter {
        status: q.status.map(Into::into),
        customer: q.customer_id.map(CustomerId::from_uuid),
        site: q.site_id.map(BranchId::from_uuid),
        from: date(&ctx, "from", q.from.as_deref())?,
        to: date(&ctx, "to", q.to.as_deref())?,
        search: q.q,
    };
    let result = invoicing::list_invoices(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(InvoicePage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Deliveries not yet on a live invoice, oldest first (at most 500), by site, customer or
/// delivery date. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/invoices/ready-to-invoice", operation_id = "list_deliveries_ready_to_invoice", tag = "finance", security(("bearer" = [])),
    params(ReadyQuery),
    responses(
        (status = 200, body = Vec<ReadyDeliveryDto>),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn ready_to_invoice(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ReadyQuery>,
) -> Result<Json<Vec<ReadyDeliveryDto>>, ApiError> {
    let filter = ReadyFilter {
        site: q.site_id.map(BranchId::from_uuid),
        customer: q.customer_id.map(CustomerId::from_uuid),
        from: date(&ctx, "from", q.from.as_deref())?,
        to: date(&ctx, "to", q.to.as_deref())?,
    };
    let ready = invoicing::ready_to_invoice(&state.directory, &p, &filter)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ready.into_iter().map(Into::into).collect()))
}

/// Drafts invoices from every delivery not yet invoiced, grouped by the timing setting. Again
/// makes nothing new; two at once make each draft once. Requires `finance.manage`, approved
/// tax codes and invoicing settings, and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/invoices/generate", operation_id = "generate_sales_invoices", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = GenerateInvoicesRequest,
    responses(
        (status = 200, body = GeneratedInvoicesDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "TAX_SETTINGS_NOT_APPROVED, INVOICING_SETTINGS_NOT_APPROVED, INVOICE_TAX or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn generate(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<GenerateInvoicesRequest>,
) -> Result<Json<GeneratedInvoicesDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.invoice.generate", "", &req)?;
    let ids = invoicing::generate_drafts(&state.directory, &p, ctx.request_id.clone(), key)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(GeneratedInvoicesDto {
        invoice_ids: ids.into_iter().map(|i| i.as_uuid()).collect(),
    }))
}

/// Issues drafts in bulk (Q1), each on its own: the answer lists each one issued or refused
/// with the code a single issue would give, and one refusal never stops the others. Requires
/// `finance.manage` and an `Idempotency-Key`; a retry with the same key answers the issued
/// ones from the first call and tries the refused ones again.
#[utoipa::path(post, path = "/api/v1/finance/invoices/issue", operation_id = "issue_sales_invoices", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = BulkIssueRequest,
    responses(
        (status = 200, body = BulkIssueDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `invoices` empty, over 100 or listing one twice"),
    ))]
pub async fn issue_many(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<BulkIssueRequest>,
) -> Result<Json<BulkIssueDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.invoice.issue_many", "", &req)?;
    let items: Vec<_> = req
        .invoices
        .iter()
        .map(|i| (SalesInvoiceId::from_uuid(i.id), i.expected_version))
        .collect();
    let outcomes = invoicing::issue_many(&state.directory, &p, ctx.request_id.clone(), key, &items)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(BulkIssueDto {
        results: outcomes
            .into_iter()
            .map(|o| BulkIssueResultDto::new(o, &ctx))
            .collect(),
    }))
}

/// One invoice: its lines, posted entry, seller details, eTIMS fields and share links.
/// Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/invoices/{invoice_id}", operation_id = "get_sales_invoice", tag = "finance", security(("bearer" = [])),
    params(("invoice_id" = Uuid, Path)),
    responses((status = 200, body = InvoiceDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_invoice(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<InvoiceDto>, ApiError> {
    Ok(Json(document(&state, &ctx, &p, id).await?))
}

/// Issues a draft: numbers it INV-<year>-<n> and posts it to the Sales journal on the invoice
/// date. Requires `finance.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/invoices/{invoice_id}/issue", operation_id = "issue_sales_invoice", tag = "finance", security(("bearer" = [])),
    params(("invoice_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = IssueInvoiceRequest,
    responses(
        (status = 200, body = InvoiceDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, PERIOD_CLOSED, OPENING_INVOICES_REQUIRED, SELLER_DETAILS_MISSING, INVOICE_ACCOUNTS or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn issue(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<IssueInvoiceRequest>,
) -> Result<Json<InvoiceDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.invoice.issue",
        &id.to_string(),
        &req,
    )?;
    invoicing::issue_invoice(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        SalesInvoiceId::from_uuid(id),
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(document(&state, &ctx, &p, id).await?))
}

/// Cancels a draft with a reason; its deliveries can be invoiced again. An issued invoice is
/// corrected by a credit note or by reversing its entry. Requires `finance.manage` and an
/// `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/invoices/{invoice_id}/cancel", operation_id = "cancel_sales_invoice", tag = "finance", security(("bearer" = [])),
    params(("invoice_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CancelInvoiceRequest,
    responses(
        (status = 200, body = InvoiceDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn cancel(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CancelInvoiceRequest>,
) -> Result<Json<InvoiceDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.invoice.cancel",
        &id.to_string(),
        &req,
    )?;
    invoicing::cancel_draft(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        SalesInvoiceId::from_uuid(id),
        req.expected_version,
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(document(&state, &ctx, &p, id).await?))
}

/// The invoice as a PDF in the customer's style: branded, or plain (no Medina band, colours or
/// contact block; the seller's registered name and KRA PIN in small print, and eTIMS when on).
/// Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/invoices/{invoice_id}/pdf", operation_id = "sales_invoice_pdf", tag = "finance", security(("bearer" = [])),
    params(("invoice_id" = Uuid, Path)),
    responses(
        (status = 200, description = "The invoice (.pdf)", content_type = "application/pdf", body = Vec<u8>),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn pdf(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let doc = invoicing::invoice_document(&state.directory, &p, SalesInvoiceId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    let mark = medina_application::compliance::status(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?
        .watermark;
    let bytes = invoice_pdf::render_marked(&doc, mark);
    let label = doc
        .invoice
        .code
        .clone()
        .unwrap_or_else(|| format!("draft-{id}"));
    let name = format!("attachment; filename=\"invoice-{label}.pdf\"")
        .replace(|c: char| !c.is_ascii() || c.is_ascii_control(), "_");
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/pdf".to_owned()),
            (header::CONTENT_DISPOSITION, name),
        ],
        bytes,
    ))
}
