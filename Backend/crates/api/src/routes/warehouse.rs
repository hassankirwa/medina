//! Warehouse routes (plan `sales-delivery`, phase 2): the packing check, sending a pick back,
//! counter hand-over, the delivery note, the dispatch board and the Ready list.

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use medina_application::AppError;
use medina_application::delivery;
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::delivery::{PackInput, WarehouseOrder};
use medina_domain::shared::ids::{BranchId, SalesOrderId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::delivery::{
    BoardDto, BoardQuery, HandOverRequest, PackRequest, ReadyList, ReadyOrderDto, SendBackRequest,
    SiteQuery, ToPickList, ToPickOrderDto, WarehouseOrderDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

async fn named(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    order: &WarehouseOrder,
) -> Result<WarehouseOrderDto, ApiError> {
    let names = names::for_warehouse_order(&state.directory, p, order)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(WarehouseOrderDto::named(order, &names))
}

/// A confirmed sales order as the warehouse sees it: each line's stage (staged, packed, in
/// transit, delivered), the batches behind it and the packing checks. Readable by whoever works
/// the order at its site (picking, dispatch, issue, stock reading or selling there).
#[utoipa::path(get, path = "/api/v1/warehouse/orders/{order_id}", operation_id = "get_warehouse_order", tag = "warehouse", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses((status = 200, body = WarehouseOrderDto), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<WarehouseOrderDto>, ApiError> {
    let o = delivery::get_order(&state.directory, &p, SalesOrderId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &o).await?))
}

/// The delivery note of an order. For a customer with the `plain` document style the
/// organization and site names and codes are left empty (G9).
#[utoipa::path(get, path = "/api/v1/warehouse/orders/{order_id}/delivery-note", operation_id = "get_delivery_note", tag = "warehouse", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses((status = 200, body = WarehouseOrderDto), (status = 404, body = ErrorBody)))]
pub async fn delivery_note(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<WarehouseOrderDto>, ApiError> {
    let o = delivery::delivery_note(&state.directory, &p, SalesOrderId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &o).await?))
}

/// The packing check: every line with picked stock counted (each count must equal what was
/// picked), the cartons and a note. The stock is then packed, ready for a run. The packer may
/// not have picked any of it (G4) unless a head of branch overrides with a reason. Needs
/// `inventory.pick` at the site (the override: `sales.order.approve_exception`).
#[utoipa::path(post, path = "/api/v1/warehouse/orders/{order_id}/pack", operation_id = "pack_order", tag = "warehouse", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = PackRequest,
    responses(
        (status = 200, body = WarehouseOrderDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN: no right at the site, or the packer picked it"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (nothing picked to check, still on a pick list), VERSION_CONFLICT or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: lines (a count that does not match), cartons, override_reason"),
    ))]
pub async fn pack(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PackRequest>,
) -> Result<Json<WarehouseOrderDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "warehouse.pack", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let o = delivery::pack(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        &PackInput {
            expected_version: req.expected_version,
            counts: req.lines.iter().map(|l| (l.line_no, l.quantity)).collect(),
            cartons: req.cartons,
            note: req.note.clone(),
            override_reason: req.override_reason.clone(),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &o).await?))
}

/// The counts did not match: the check is recorded as sent back with the reason and the
/// picked stock stays in staging for the picker to put right. Needs `inventory.pick`.
#[utoipa::path(post, path = "/api/v1/warehouse/orders/{order_id}/send-back", operation_id = "send_back_order", tag = "warehouse", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = SendBackRequest,
    responses(
        (status = 200, body = WarehouseOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: reason"),
    ))]
pub async fn send_back(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<SendBackRequest>,
) -> Result<Json<WarehouseOrderDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "warehouse.send_back", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let o = delivery::send_back(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        req.expected_version,
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &o).await?))
}

/// Counter hand-over of a collect order (G10): the stock its lines hold is picked and issued
/// from the shelf in one step, consuming the reservation. Needs `inventory.issue.post` at the
/// site (sales clerks hold it).
#[utoipa::path(post, path = "/api/v1/warehouse/orders/{order_id}/hand-over", operation_id = "hand_over_order", tag = "warehouse", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = HandOverRequest,
    responses(
        (status = 200, body = WarehouseOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (a delivery order, on a pick list, already picked, nothing held), VERSION_CONFLICT or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn hand_over(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<HandOverRequest>,
) -> Result<Json<WarehouseOrderDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "warehouse.hand_over", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let o = delivery::hand_over(
        &state.directory,
        &p,
        &meta,
        SalesOrderId::from_uuid(id),
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &o).await?))
}

/// Order counts by stage at one site (to pick, picking, to pack, sent back, ready, on the
/// road), in total and by route; `date` narrows to orders requested for that day.
#[utoipa::path(get, path = "/api/v1/warehouse/board", operation_id = "get_dispatch_board", tag = "warehouse", security(("bearer" = [])),
    params(BoardQuery),
    responses((status = 200, body = BoardDto), (status = 404, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn board(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<BoardQuery>,
) -> Result<Json<BoardDto>, ApiError> {
    let date = match q.date.as_deref() {
        None => None,
        Some(raw) => Some(
            medina_application::credit::parse_date(raw)
                .ok_or_else(|| ctx.err(AppError::field("date", "a date YYYY-MM-DD")))?,
        ),
    };
    let b = delivery::board(&state.directory, &p, BranchId::from_uuid(q.site_id), date)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(BoardDto::from(&b)))
}

/// Packed orders at one site waiting for a run, oldest check first.
#[utoipa::path(get, path = "/api/v1/warehouse/ready", operation_id = "list_ready_orders", tag = "warehouse", security(("bearer" = [])),
    params(SiteQuery),
    responses((status = 200, body = ReadyList), (status = 404, body = ErrorBody)))]
pub async fn ready(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<SiteQuery>,
) -> Result<Json<ReadyList>, ApiError> {
    let items = delivery::ready(&state.directory, &p, BranchId::from_uuid(q.site_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ReadyList {
        items: items.iter().map(ReadyOrderDto::from).collect(),
    }))
}

/// Confirmed orders at one site with held stock not yet on a pick list: what to pick next,
/// requested delivery date first. No prices.
#[utoipa::path(get, path = "/api/v1/warehouse/to-pick", operation_id = "list_orders_to_pick", tag = "warehouse", security(("bearer" = [])),
    params(SiteQuery),
    responses((status = 200, body = ToPickList), (status = 404, body = ErrorBody)))]
pub async fn to_pick(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<SiteQuery>,
) -> Result<Json<ToPickList>, ApiError> {
    let items = delivery::to_pick(&state.directory, &p, BranchId::from_uuid(q.site_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ToPickList {
        items: items.iter().map(ToPickOrderDto::from).collect(),
    }))
}
