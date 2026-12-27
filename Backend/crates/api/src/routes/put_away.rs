//! Put-away and refill (warehouse plan Phase 5: 11.1 steps 4-5, 11.5; ADR 0022).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::AppError;
use medina_application::ports::put_away::SetPickBin;
use medina_application::put_away::{self, Goods, PutAwayInput, SuggestInput, TakeInput};
use medina_domain::shared::ids::{BatchId, BranchId, LocationId, SkuId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::put_away::{
    CancelTaskRequest, PickBinSettingDto, PutAwayDto, PutAwayGoodsRequest, PutAwayRequest,
    PutAwaySuggestionDto, SetPickBinRequest, SuggestRequest, TakeRefillRequest, TaskListQuery,
    TaskVersionRequest, WaitingStockDto, WarehouseTaskDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

fn goods(g: &PutAwayGoodsRequest) -> Result<Goods, AppError> {
    match (g.handling_unit_id, g.sku_id, g.batch_id, g.quantity) {
        (Some(unit), None, None, None) => Ok(Goods::Unit(unit)),
        (None, Some(sku), Some(batch), Some(quantity)) => Ok(Goods::Loose {
            sku: SkuId::from_uuid(sku),
            batch: BatchId::from_uuid(batch),
            quantity,
        }),
        _ => Err(AppError::field(
            "handling_unit_id",
            "give a pallet or case, or a SKU, batch and quantity",
        )),
    }
}

/// Released stock waiting to be put away at the site (receiving, quarantine, hold and staging
/// zones). Requires `warehouse.stock.move` at the site.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/put-away", operation_id = "list_put_away", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    responses((status = 200, body = Vec<WaitingStockDto>), (status = 403, body = ErrorBody)))]
pub async fn waiting(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(branch_id): ApiPath<Uuid>,
) -> Result<Json<Vec<WaitingStockDto>>, ApiError> {
    let rows = put_away::waiting(&state.directory, &p, BranchId::from_uuid(branch_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// Bins for the goods, best first: the zone their product belongs in (cold, controlled, bulk
/// for whole cases, pick for part cases, or a dispatch lane), no look-alike next door, a bin
/// already holding the product first, then the nearest and lowest.
#[utoipa::path(post, path = "/api/v1/branches/{branch_id}/put-away/suggestions", operation_id = "suggest_put_away", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    request_body = SuggestRequest,
    responses(
        (status = 200, body = PutAwaySuggestionDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NOT_RELEASED, CONTROLLED_UNKNOWN, MIXED_STORAGE, WHOLE_UNIT_ONLY, UNIT_NOT_HERE or NO_BIN"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn suggest(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(branch_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<SuggestRequest>,
) -> Result<Json<PutAwaySuggestionDto>, ApiError> {
    let input = SuggestInput {
        from: LocationId::from_uuid(req.goods.from_location_id),
        goods: goods(&req.goods).map_err(|e| ctx.err(e))?,
        to_dispatch: req.to_dispatch,
    };
    let s = put_away::suggest(&state.directory, &p, BranchId::from_uuid(branch_id), &input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(s.into()))
}

/// Puts released stock in the scanned bin, or a whole pallet in a dispatch lane. Any bin that
/// passes the rules may be used; storage rules are refused by any route (`STORAGE_RULE`).
#[utoipa::path(post, path = "/api/v1/branches/{branch_id}/put-away", operation_id = "put_away", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = PutAwayRequest,
    responses(
        (status = 201, body = PutAwayDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NOT_RELEASED, STORAGE_RULE, ZONE_STATUS, WHOLE_UNIT_ONLY, UNIT_NOT_HERE or INSUFFICIENT_STOCK"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn put(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(branch_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PutAwayRequest>,
) -> Result<(StatusCode, Json<PutAwayDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "warehouse.put_away",
        &branch_id.to_string(),
        &req,
    )?;
    let input = PutAwayInput {
        from: LocationId::from_uuid(req.goods.from_location_id),
        to: LocationId::from_uuid(req.to_location_id),
        goods: goods(&req.goods).map_err(|e| ctx.err(e))?,
    };
    let done = put_away::put_away(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BranchId::from_uuid(branch_id),
        &input,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(done.into())))
}

/// The site's pick bins with a minimum and maximum. Requires `warehouse.bins.manage` or
/// `warehouse.stock.move` at the site.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/pick-bin-settings", operation_id = "list_pick_bin_settings", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    responses((status = 200, body = Vec<PickBinSettingDto>), (status = 403, body = ErrorBody)))]
pub async fn settings(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(branch_id): ApiPath<Uuid>,
) -> Result<Json<Vec<PickBinSettingDto>>, ApiError> {
    let rows = put_away::pick_bin_settings(&state.directory, &p, BranchId::from_uuid(branch_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// Sets a pick bin's product, minimum and maximum (base units). A bin already below its new
/// minimum gets its refill task. Requires `warehouse.bins.manage` at the site.
#[utoipa::path(put, path = "/api/v1/branches/{branch_id}/pick-bin-settings/{location_id}", operation_id = "set_pick_bin", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), ("location_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = SetPickBinRequest,
    responses(
        (status = 200, body = PickBinSettingDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NOT_PICK_BIN, PICK_BIN_SETTING (the product may not be stored there, or more than the bin holds) or a version conflict"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn set_setting(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((branch_id, location_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(req): ApiJson<SetPickBinRequest>,
) -> Result<Json<PickBinSettingDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "warehouse.pick_bin.set",
        &location_id.to_string(),
        &req,
    )?;
    let s = put_away::set_pick_bin(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &SetPickBin {
            site: BranchId::from_uuid(branch_id),
            location: LocationId::from_uuid(location_id),
            sku: SkuId::from_uuid(req.sku_id),
            min_units: req.min_units,
            max_units: req.max_units,
            expected_version: req.expected_version,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(s.into()))
}

/// The site's warehouse tasks: open ones (default) or the last 200. Requires
/// `warehouse.stock.move` at the site.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/warehouse-tasks", operation_id = "list_warehouse_tasks", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), TaskListQuery),
    responses((status = 200, body = Vec<WarehouseTaskDto>), (status = 403, body = ErrorBody)))]
pub async fn tasks(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(branch_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<TaskListQuery>,
) -> Result<Json<Vec<WarehouseTaskDto>>, ApiError> {
    let open_only = match q.status.as_deref() {
        None | Some("open") => true,
        Some("all") => false,
        Some(_) => {
            return Err(ctx.err(AppError::field("status", "must be open or all")));
        }
    };
    let rows = put_away::tasks(
        &state.directory,
        &p,
        BranchId::from_uuid(branch_id),
        open_only,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// One task; an open refill lists where to take it from, earliest expiry first.
#[utoipa::path(get, path = "/api/v1/warehouse-tasks/{task_id}", operation_id = "get_warehouse_task", tag = "warehouse", security(("bearer" = [])),
    params(("task_id" = Uuid, Path)),
    responses((status = 200, body = WarehouseTaskDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn task(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(task_id): ApiPath<Uuid>,
) -> Result<Json<WarehouseTaskDto>, ApiError> {
    let t = put_away::task(&state.directory, &p, task_id)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(t.into()))
}

/// Takes a refill from released stock: into the goods lift when the bins are in different
/// halls (`in_lift`), else straight into the pick bin (`done`). A later lot than the earliest
/// waiting needs `lot_reason`.
#[utoipa::path(post, path = "/api/v1/warehouse-tasks/{task_id}/take", operation_id = "take_refill", tag = "warehouse", security(("bearer" = [])),
    params(("task_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = TakeRefillRequest,
    responses(
        (status = 200, body = WarehouseTaskDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "TASK_NOT_OPEN, NOT_RELEASED, LOT_ORDER, STORAGE_RULE or a version conflict"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn take(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(task_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<TakeRefillRequest>,
) -> Result<Json<WarehouseTaskDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "warehouse.refill.take",
        &task_id.to_string(),
        &req,
    )?;
    let t = put_away::take_refill(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        task_id,
        &TakeInput {
            expected_version: req.expected_version,
            from: LocationId::from_uuid(req.from_location_id),
            batch: BatchId::from_uuid(req.batch_id),
            quantity: req.quantity,
            lot_reason: req.lot_reason,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(t.into()))
}

/// Takes a refill out of the lift into its pick bin.
#[utoipa::path(post, path = "/api/v1/warehouse-tasks/{task_id}/place", operation_id = "place_refill", tag = "warehouse", security(("bearer" = [])),
    params(("task_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = TaskVersionRequest,
    responses(
        (status = 200, body = WarehouseTaskDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "TASK_NOT_IN_LIFT or a version conflict"),
    ))]
pub async fn place(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(task_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<TaskVersionRequest>,
) -> Result<Json<WarehouseTaskDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "warehouse.refill.place",
        &task_id.to_string(),
        &req,
    )?;
    let t = put_away::place_refill(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        task_id,
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(t.into()))
}

/// Cancels an open task, with a reason.
#[utoipa::path(post, path = "/api/v1/warehouse-tasks/{task_id}/cancel", operation_id = "cancel_warehouse_task", tag = "warehouse", security(("bearer" = [])),
    params(("task_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CancelTaskRequest,
    responses(
        (status = 200, body = WarehouseTaskDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "TASK_NOT_OPEN or a version conflict"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn cancel(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(task_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CancelTaskRequest>,
) -> Result<Json<WarehouseTaskDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "warehouse.task.cancel",
        &task_id.to_string(),
        &req,
    )?;
    let t = put_away::cancel_task(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        task_id,
        req.expected_version,
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(t.into()))
}
