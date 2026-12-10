//! Pick list routes (plan `sales-delivery`, phase 1). The warehouse picks confirmed orders
//! into the site's dispatch staging location; stock leaves the ledger only at delivery (G1).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::fulfilment;
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::fulfilment::{NewPickList, PickInput, PickList, PickTake};
use medina_domain::shared::ids::{BatchId, BranchId, LocationId, PickListId, SalesOrderId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::fulfilment::{
    CreatePickListRequest, PickLineRequest, PickListDto, PickListPage, PickListQuery,
    PickListSummaryDto, ShortLineRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

async fn named(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    list: &PickList,
) -> Result<PickListDto, ApiError> {
    let names = names::for_pick_lists(&state.directory, p, &[list])
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(PickListDto::named(list, &names))
}

/// Pick lists at the sites the caller may read (`inventory.pick` or `inventory.stock.read`),
/// newest first.
#[utoipa::path(get, path = "/api/v1/pick-lists", operation_id = "list_pick_lists", tag = "fulfilment", security(("bearer" = [])),
    params(PickListQuery),
    responses((status = 200, body = PickListPage)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PickListQuery>,
) -> Result<Json<PickListPage>, ApiError> {
    let items = fulfilment::list_pick_lists(
        &state.directory,
        &p,
        q.status.map(Into::into),
        q.site_id.map(BranchId::from_uuid),
        i64::from(q.limit.unwrap_or(50)),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(PickListPage {
        items: items.iter().map(PickListSummaryDto::from).collect(),
    }))
}

/// Makes a pick list of confirmed orders of one site: each order line still reserved and not
/// on another open list, in walking order. The orders become `picking`. Needs `inventory.pick`
/// at the site.
#[utoipa::path(post, path = "/api/v1/pick-lists", operation_id = "create_pick_list", tag = "fulfilment", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CreatePickListRequest,
    responses(
        (status = 201, body = PickListDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (an order not confirmed, or nothing left to pick) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: order_ids"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreatePickListRequest>,
) -> Result<(StatusCode, Json<PickListDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "pick_lists.create", "", &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let list = fulfilment::create_pick_list(
        &state.directory,
        &p,
        &meta,
        &NewPickList {
            site: BranchId::from_uuid(req.site_id),
            orders: req
                .order_ids
                .iter()
                .copied()
                .map(SalesOrderId::from_uuid)
                .collect(),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(named(&state, &ctx, &p, &list).await?),
    ))
}

/// One pick list with what to take for each pending line and what was taken.
#[utoipa::path(get, path = "/api/v1/pick-lists/{pick_list_id}", operation_id = "get_pick_list", tag = "fulfilment", security(("bearer" = [])),
    params(("pick_list_id" = Uuid, Path)),
    responses((status = 200, body = PickListDto), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PickListDto>, ApiError> {
    let list = fulfilment::get_pick_list(&state.directory, &p, PickListId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &list).await?))
}

#[allow(clippy::too_many_arguments)]
async fn record(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    headers: &HeaderMap,
    scope: &str,
    (id, line_no): (Uuid, i32),
    input: PickInput,
    body: &impl serde::Serialize,
) -> Result<Json<PickListDto>, ApiError> {
    let key = idempotency_key(headers, ctx, scope, &format!("{id}/{line_no}"), body)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let list = fulfilment::record_pick(
        &state.directory,
        p,
        &meta,
        PickListId::from_uuid(id),
        line_no,
        &input,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(state, ctx, p, &list).await?))
}

/// Records one line as picked: the batches and units taken (a batch the line did not hold is
/// a swap, refused if another order holds it, and needing `swap_reason` when it expires later
/// than the earliest the line held). Fewer units than asked need `short_reason`; the rest is
/// backordered or cancelled as the order line says. Consumes the line's reservation and moves
/// the stock into dispatch staging. Needs `inventory.pick` at the site.
#[utoipa::path(post, path = "/api/v1/pick-lists/{pick_list_id}/lines/{line_no}/pick", operation_id = "record_pick", tag = "fulfilment", security(("bearer" = [])),
    params(("pick_list_id" = Uuid, Path), ("line_no" = i32, Path), ("Idempotency-Key" = String, Header)),
    request_body = PickLineRequest,
    responses(
        (status = 200, body = PickListDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, STOCK_RESERVED (another order holds the batch), INSUFFICIENT_STOCK, BATCH_EXPIRED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: picks, short_reason, short_note, swap_reason"),
    ))]
pub async fn pick(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, line_no)): ApiPath<(Uuid, i32)>,
    ApiJson(req): ApiJson<PickLineRequest>,
) -> Result<Json<PickListDto>, ApiError> {
    let input = PickInput {
        expected_version: req.expected_version,
        takes: req
            .picks
            .iter()
            .map(|t| PickTake {
                location_id: LocationId::from_uuid(t.location_id),
                batch_id: BatchId::from_uuid(t.batch_id),
                quantity: t.quantity,
            })
            .collect(),
        short_reason: req.short_reason.map(Into::into),
        short_note: req.short_note.clone(),
        swap_reason: req.swap_reason.clone(),
    };
    record(
        &state,
        &ctx,
        &p,
        &headers,
        "pick_lists.pick",
        (id, line_no),
        input,
        &req,
    )
    .await
}

/// Records that nothing of a line was found: all of it is short, backordered or cancelled as
/// the order line says, and its reservation is released. Needs `inventory.pick` at the site.
#[utoipa::path(post, path = "/api/v1/pick-lists/{pick_list_id}/lines/{line_no}/short", operation_id = "record_short_pick", tag = "fulfilment", security(("bearer" = [])),
    params(("pick_list_id" = Uuid, Path), ("line_no" = i32, Path), ("Idempotency-Key" = String, Header)),
    request_body = ShortLineRequest,
    responses(
        (status = 200, body = PickListDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: short_reason, short_note"),
    ))]
pub async fn short(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, line_no)): ApiPath<(Uuid, i32)>,
    ApiJson(req): ApiJson<ShortLineRequest>,
) -> Result<Json<PickListDto>, ApiError> {
    let input = PickInput {
        expected_version: req.expected_version,
        takes: Vec::new(),
        short_reason: Some(req.short_reason.into()),
        short_note: req.short_note.clone(),
        swap_reason: None,
    };
    record(
        &state,
        &ctx,
        &p,
        &headers,
        "pick_lists.short",
        (id, line_no),
        input,
        &req,
    )
    .await
}
