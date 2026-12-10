//! Sales order routes (plan `sales-orders`, phase 2): one workflow for every channel. A draft
//! is written and replaced whole; confirming freezes prices, reserves stock earliest expiry
//! first and confirms the order or sends it for approval (price, credit, licence exceptions,
//! decided by a second person); what is left of a confirmed order is cancelled with a reason;
//! backorders are allocated by staff.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::sales_orders::{
    BackorderFilter, CancelInput, ExceptionDecisionInput, OrderFilter,
};
use medina_application::sales_orders::{self, ConfirmInput, DraftInput, OrderView};
use medina_domain::shared::ids::{BranchId, CustomerId, OrderExceptionId, SalesOrderId, SkuId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::sales_orders::{
    AllocateRequest, BackorderDto, BackorderQuery, CancelRequest, ConfirmRequest, DecisionRequest,
    DraftOrderRequest, SalesOrderDto, SalesOrderPage, SalesOrderQuery, SalesOrderSummaryDto,
    VersionRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

async fn named(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    view: OrderView,
) -> Result<SalesOrderDto, ApiError> {
    let names = names::for_sales_orders(&state.directory, p, &[&view.order])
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
        page.items.iter().map(|o| o.created_by),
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
