//! Sales order routes (plan `sales-orders`, phase 2): one workflow for every channel. A draft
//! is written and replaced whole; confirming freezes prices, reserves stock earliest expiry
//! first and confirms the order or sends it for approval (price, credit, licence exceptions,
//! decided by a second person); what is left of a confirmed order is cancelled with a reason;
//! backorders are allocated by staff.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::sales_orders::{
    BackorderFilter, CancelInput, ExceptionDecisionInput, OrderFilter,
};
use medina_application::sales_orders::{self, ConfirmInput, DraftInput, OrderView};
use medina_domain::shared::ids::{
    BranchId, CustomerId, OrderExceptionId, SalesOrderAttachmentId, SalesOrderId, SkuId, UserId,
};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::sales_orders::{
    AllocateRequest, BackorderDto, BackorderQuery, CancelRequest, ChangeDeliveryRequest,
    ConfirmRequest, DecisionRequest, DraftOrderRequest, OrderAttachmentDto, OrderEventList,
    SalesOrderDto, SalesOrderPage, SalesOrderQuery, SalesOrderSummaryDto, VersionRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

async fn named(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    view: OrderView,
) -> Result<SalesOrderDto, ApiError> {
    let names = names::for_order_view(&state.directory, p, &view)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(SalesOrderDto::named(view, &names))
}

fn draft(ctx: &RequestContext, req: &DraftOrderRequest) -> Result<DraftInput, ApiError> {
    req.input().ok_or_else(|| {
        ApiError::validation(
            ctx,
            "requested_delivery_on",
            "must be a date such as 2027-01-15",
        )
    })
}

fn day(
    ctx: &RequestContext,
    field: &str,
    raw: Option<&str>,
) -> Result<Option<time::Date>, ApiError> {
    match raw.map(str::trim).filter(|d| !d.is_empty()) {
        None => Ok(None),
        Some(d) => medina_application::credit::parse_date(d)
            .map(Some)
            .ok_or_else(|| ApiError::validation(ctx, field, "must be a date such as 2027-01-15")),
    }
}

/// Orders sold from the sites the caller reads, newest first. Readers: `sales.order.create`,
/// `sales.order.confirm`, `sales.order.approve_exception` or `pricing.override` at the site;
/// `customers.credit.approve` everywhere.
#[utoipa::path(get, path = "/api/v1/sales-orders", operation_id = "list_sales_orders", tag = "sales-orders", security(("bearer" = [])),
    params(SalesOrderQuery),
    responses(
        (status = 200, body = SalesOrderPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The site is not one the caller reads"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<SalesOrderQuery>,
) -> Result<Json<SalesOrderPage>, ApiError> {
    let filter = OrderFilter {
        status: q.status.map(Into::into),
        channel: q.channel.map(Into::into),
        site: q.site_id.map(BranchId::from_uuid),
        customer: q.customer_id.map(CustomerId::from_uuid),
        created_by: None,
        salesperson: q.salesperson_id.map(UserId::from_uuid),
        text: q.q.clone(),
        from: day(&ctx, "from", q.from.as_deref())?,
        to: day(&ctx, "to", q.to.as_deref())?,
        backordered: q.backordered.unwrap_or(false),
        visible: None,
        before: q.before,
        limit: q.limit.unwrap_or(50),
    };
    let page = sales_orders::list(&state.directory, &p, filter, q.mine.unwrap_or(false))
        .await
        .map_err(|e| ctx.err(e))?;
    let names = names::for_users(
        &state.directory,
        &p,
        page.items
            .iter()
            .flat_map(|o| [o.created_by, o.salesperson_id]),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(SalesOrderPage {
        items: page
            .items
            .into_iter()
            .map(|o| SalesOrderSummaryDto::named(o, &page.branches, &names))
            .collect(),
        next_before: page.next_before,
    }))
}

/// Writes a draft order. Requires `sales.order.create` at the selling site, `customers.read`
/// and an `Idempotency-Key`. A blocked customer gets no new orders.
#[utoipa::path(post, path = "/api/v1/sales-orders", operation_id = "create_sales_order", tag = "sales-orders", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = DraftOrderRequest,
    responses(
        (status = 201, body = SalesOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The customer or site is not found"),
        (status = 409, body = ErrorBody, description = "CUSTOMER_BLOCKED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED (site, delivery address, a line's SKU, unit, quantity or price)"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<DraftOrderRequest>,
) -> Result<(StatusCode, Json<SalesOrderDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "sales_orders.create", "", &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let input = draft(&ctx, &req)?;
    let view = sales_orders::create(&state.directory, &p, &meta, &input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(named(&state, &ctx, &p, view).await?),
    ))
}

/// One order with its lines, exceptions and, for a draft, what confirming would do now
/// (prices, stock, credit, licence; the quotation view).
#[utoipa::path(get, path = "/api/v1/sales-orders/{order_id}", operation_id = "get_sales_order", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses(
        (status = 200, body = SalesOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<SalesOrderDto>, ApiError> {
    let view = sales_orders::get(&state.directory, &p, SalesOrderId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Replaces a draft whole at its version (`expected_version`; a stale one is 409). Requires
/// `sales.order.create` at the site and an `Idempotency-Key`. A confirmed order is never edited.
#[utoipa::path(put, path = "/api/v1/sales-orders/{order_id}", operation_id = "replace_sales_order", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = DraftOrderRequest,
    responses(
        (status = 200, body = SalesOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (no longer a draft) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn replace(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<DraftOrderRequest>,
) -> Result<Json<SalesOrderDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "sales_orders.replace",
        &id.to_string(),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let expected = req
        .expected_version
        .ok_or_else(|| ApiError::validation(&ctx, "expected_version", "is required"))?;
    let input = draft(&ctx, &req)?;
    let view = sales_orders::replace(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        expected,
        &input,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Confirms a draft, or an order whose approval hold ran out: prices are frozen, stock is
/// reserved earliest expiry first (short lines backordered or cancelled as each line says), and
/// the order is confirmed or, with an exception, waits for approval holding its stock 4 hours.
/// Requires `sales.order.confirm` at the site and an `Idempotency-Key`; a retry with the same
/// key returns the same order.
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/confirm", operation_id = "confirm_sales_order", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ConfirmRequest,
    responses(
        (status = 200, body = SalesOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NO_PRICE, NOT_GENERAL_SALE, CUSTOMER_ON_HOLD, CUSTOMER_BLOCKED, VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED (credit_reason: over the limit; licence_reason: licence expired)"),
    ))]
pub async fn confirm(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ConfirmRequest>,
) -> Result<Json<SalesOrderDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "sales_orders.confirm",
        &id.to_string(),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = sales_orders::confirm(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        &ConfirmInput {
            expected_version: req.expected_version,
            credit_reason: req.credit_reason.clone(),
            licence_reason: req.licence_reason.clone(),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Approves or rejects one exception. Price: `pricing.override` at the site. Credit:
/// `sales.order.approve_exception` at the site or `customers.credit.approve`. Licence:
/// `sales.order.approve_exception` at the site. Never by whoever wrote, edited or confirmed the
/// order. The last approval confirms the order; a rejection returns it to draft and releases
/// its stock. Rejecting, and approving credit or licence, need a comment.
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/exceptions/{exception_id}/decision", operation_id = "decide_sales_order_exception", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("exception_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = DecisionRequest,
    responses(
        (status = 200, body = SalesOrderDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "HOLD_EXPIRED, CUSTOMER_ON_HOLD, CUSTOMER_BLOCKED, VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED (comment)"),
    ))]
pub async fn decide(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, exception)): ApiPath<(Uuid, Uuid)>,
    ApiJson(req): ApiJson<DecisionRequest>,
) -> Result<Json<SalesOrderDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "sales_orders.decide",
        &format!("{id}/{exception}"),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = sales_orders::decide(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        &ExceptionDecisionInput {
            expected_version: req.expected_version,
            exception: OrderExceptionId::from_uuid(exception),
            decision: req.decision.into(),
            comment: req.comment.clone(),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Cancels a draft or an order, or what is left of one line, with a reason; its reservations
/// are released exactly. A draft needs `sales.order.create`, a confirmed or waiting order
/// `sales.order.confirm` at the site.
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/cancel", operation_id = "cancel_sales_order", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CancelRequest,
    responses(
        (status = 200, body = SalesOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: reason, line_no"),
    ))]
pub async fn cancel(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CancelRequest>,
) -> Result<Json<SalesOrderDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "sales_orders.cancel", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = sales_orders::cancel(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        &CancelInput {
            expected_version: req.expected_version,
            line_no: req.line_no,
            reason: req.reason.clone(),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Holds the stock of an order awaiting approval for 4 more hours from now (BD-08). Requires
/// `sales.order.confirm` at the site; refused once the hold has run out (confirm again).
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/extend-hold", operation_id = "extend_sales_order_hold", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = VersionRequest,
    responses(
        (status = 200, body = SalesOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "HOLD_EXPIRED, VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn extend_hold(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<VersionRequest>,
) -> Result<Json<SalesOrderDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "sales_orders.extend_hold",
        &id.to_string(),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = sales_orders::extend_hold(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Reserves stock for a backordered line now, in whole units, up to what is free (BD-57: staff
/// allocate, oldest first suggested). Requires `sales.order.confirm` at the site.
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/lines/{line_no}/allocate", operation_id = "allocate_sales_order_line", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("line_no" = i32, Path), ("Idempotency-Key" = String, Header)),
    request_body = AllocateRequest,
    responses(
        (status = 200, body = SalesOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INSUFFICIENT_STOCK, VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED (quantity)"),
    ))]
pub async fn allocate(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, line_no)): ApiPath<(Uuid, i32)>,
    ApiJson(req): ApiJson<AllocateRequest>,
) -> Result<Json<SalesOrderDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "sales_orders.allocate",
        &format!("{id}/{line_no}"),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = sales_orders::allocate(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        req.expected_version,
        line_no,
        req.quantity,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Backordered lines of confirmed orders at the sites where the caller confirms orders, oldest
/// first, with the whole units free to reserve now.
#[utoipa::path(get, path = "/api/v1/sales-orders/backorders", operation_id = "list_backorders", tag = "sales-orders", security(("bearer" = [])),
    params(BackorderQuery),
    responses(
        (status = 200, body = Vec<BackorderDto>),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn backorders(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<BackorderQuery>,
) -> Result<Json<Vec<BackorderDto>>, ApiError> {
    let rows = sales_orders::backorders(
        &state.directory,
        &p,
        BackorderFilter {
            site: q.site_id.map(BranchId::from_uuid),
            sku: q.sku_id.map(SkuId::from_uuid),
            visible: None,
            limit: q.limit.unwrap_or(200),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names::for_skus(&state.directory, &p, rows.iter().map(|r| r.sku_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(
        rows.into_iter()
            .map(|r| BackorderDto::named(r, &names))
            .collect(),
    ))
}

/// Changes how a confirmed order reaches the customer: delivered straight from the selling
/// site to one of the customer's addresses, or collected there, and the requested date. Allowed
/// while the order is awaiting approval, confirmed, picking or packed, until it is put on a
/// delivery run. Requires `sales.order.create` or `sales.order.confirm` at the site,
/// `expected_version` and an `Idempotency-Key`. Audited (`sales.order.delivery_changed`).
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/delivery", operation_id = "change_sales_order_delivery", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ChangeDeliveryRequest,
    responses(
        (status = 200, body = SalesOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (a draft, on a delivery run, dispatched, delivered or cancelled), VERSION_CONFLICT or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED (delivery_label, requested_delivery_on)"),
    ))]
pub async fn change_delivery(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ChangeDeliveryRequest>,
) -> Result<Json<SalesOrderDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "sales_orders.change_delivery",
        &id.to_string(),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let input = req.input().ok_or_else(|| {
        ApiError::validation(
            &ctx,
            "requested_delivery_on",
            "must be a date such as 2027-01-15",
        )
    })?;
    let view = sales_orders::change_delivery(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        &input,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AttachmentUploadQuery {
    /// The file's name as picked (folders are dropped).
    pub file_name: String,
}

/// Keeps a file with an order (the customer's PO, a photo of the WhatsApp request): the body
/// is the file, PDF, PNG, JPEG or WebP read from its bytes, up to 10 MiB; at most 10 per
/// order; the same file twice is refused. Requires `sales.order.create` or
/// `sales.order.confirm` at the site; any order but a cancelled one. Audited
/// (`sales.order.attachment_added`).
#[utoipa::path(post, path = "/api/v1/sales-orders/{order_id}/attachments", operation_id = "upload_sales_order_attachment", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), AttachmentUploadQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, body = OrderAttachmentDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "ATTACHMENT_LIMIT (10 files), DUPLICATE_ATTACHMENT or INVALID_STATE (cancelled)"),
        (status = 413, body = ErrorBody, description = "Over 10 MiB"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `file` (empty, or not PDF, PNG, JPEG or WebP), `file_name`"),
    ))]
pub async fn upload_attachment(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<AttachmentUploadQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<(StatusCode, Json<OrderAttachmentDto>), ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 10 MiB, or could not be read",
            &ctx,
        )
    })?;
    let a = sales_orders::add_attachment(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SalesOrderId::from_uuid(id),
        &q.file_name,
        &body,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names::for_users(&state.directory, &p, [a.uploaded_by])
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(OrderAttachmentDto::named(&a, &names)),
    ))
}

/// A file name safe inside a `Content-Disposition` header: ASCII letters, digits, `.-_ ` kept,
/// anything else `_`.
fn header_file_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Downloads a file kept with an order. Readers of the order.
#[utoipa::path(get, path = "/api/v1/sales-orders/{order_id}/attachments/{attachment_id}/content", operation_id = "download_sales_order_attachment", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("attachment_id" = Uuid, Path)),
    responses(
        (status = 200, content_type = "application/octet-stream", body = Vec<u8>, description = "The file, as `application/pdf`, `image/png`, `image/jpeg` or `image/webp`"),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn download_attachment(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, attachment)): ApiPath<(Uuid, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    let (a, bytes) = sales_orders::attachment(
        &state.directory,
        &p,
        SalesOrderId::from_uuid(id),
        SalesOrderAttachmentId::from_uuid(attachment),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        [
            (header::CONTENT_TYPE, a.content_type.clone()),
            (
                header::CONTENT_DISPOSITION,
                format!("inline; filename=\"{}\"", header_file_name(&a.file_name)),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        bytes,
    ))
}

/// The order's history from the audit log, oldest first (write order): created, edited,
/// confirmed, exceptions decided, delivery changed, files attached, cancelled … with who did
/// it. Readers of the order; at most 500 events.
#[utoipa::path(get, path = "/api/v1/sales-orders/{order_id}/events", operation_id = "list_sales_order_events", tag = "sales-orders", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses(
        (status = 200, body = OrderEventList),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn events(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<OrderEventList>, ApiError> {
    let items = sales_orders::events(&state.directory, &p, SalesOrderId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(OrderEventList {
        items: items.into_iter().map(Into::into).collect(),
    }))
}
