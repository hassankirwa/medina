//! Stock count routes (stock take; plan `stock-take`, ADR 0018). Starting needs
//! `inventory.count.post` or `inventory.count.approve` at the site; counting and submitting
//! `inventory.count.post`; recount, approve, cancel and lifting the freeze
//! `inventory.count.approve` (recount and approve never by someone who counted or submitted:
//! SELF_APPROVAL). Commands take an `Idempotency-Key`; steps the count's `expected_version`,
//! line saves the line's.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::counts::{self, FoundInput, StartInput};
use medina_application::identity::Principal;
use medina_application::ports::counts::{CountFilter, StockCount};
use medina_domain::shared::ids::{BranchId, StockCountId, StockCountLineId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::counts::{
    ApproveCountRequest, CountLineDto, CountQuery, CountReasonRequest, CountVersionRequest,
    FoundLineRequest, RecountRequest, SaveCountLineRequest, StartCountRequest, StockCountDto,
    StockCountPage,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

fn dto(p: &Principal, c: StockCount) -> StockCountDto {
    let blind = counts::blind(p, c.branch_id);
    StockCountDto::new(c, blind)
}

/// Counts at the sites the caller counts or reviews at, newest first.
#[utoipa::path(get, path = "/api/v1/stock-counts", operation_id = "list_stock_counts", tag = "stock-counts", security(("bearer" = [])),
    params(CountQuery),
    responses(
        (status = 200, body = StockCountPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The site is not one the caller counts at"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<CountQuery>,
) -> Result<Json<StockCountPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = CountFilter {
        site: q.site_id.map(BranchId::from_uuid),
        status: q.status.map(Into::into),
        visible: Vec::new(),
    };
    let result = counts::list(&state.directory, &p, filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(StockCountPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Starts a count: numbers it for the site (SC-<branch>-000001) and makes its sheet from the
/// scope's balances now.
#[utoipa::path(post, path = "/api/v1/stock-counts", operation_id = "start_stock_count", tag = "stock-counts", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = StartCountRequest,
    responses(
        (status = 201, body = StockCountDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "COUNT_SCOPE_OPEN (a location + SKU is already in an open count), COUNT_TOO_LARGE (over 20 000 sheet lines), IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `site_id`, `location_ids[i]` (not the site's, inactive, transit or dispatch staging), `sku_ids[i]`, `product_ids` (no SKUs), `note`"),
    ))]
pub async fn start(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<StartCountRequest>,
) -> Result<(StatusCode, Json<StockCountDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "stock_counts.start", "", &req)?;
    let c = counts::start(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &StartInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(dto(&p, c))))
}

/// One count with its scope and lines. Counters see it blind; reviewers see expected
/// quantities, variances, moved balances and reserved shortfalls; cost readers the value.
#[utoipa::path(get, path = "/api/v1/stock-counts/{count_id}", operation_id = "get_stock_count", tag = "stock-counts", security(("bearer" = [])),
    params(("count_id" = Uuid, Path)),
    responses((status = 200, body = StockCountDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<StockCountDto>, ApiError> {
    let c = counts::get(&state.directory, &p, StockCountId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(dto(&p, c)))
}

/// Saves a count on a sheet line (`inventory.count.post`): the balance now becomes its
/// expected quantity. Saving again replaces it (kept in the history).
#[utoipa::path(put, path = "/api/v1/stock-counts/{count_id}/lines/{line_id}", operation_id = "save_stock_count_line", tag = "stock-counts", security(("bearer" = [])),
    params(("count_id" = Uuid, Path), ("line_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = SaveCountLineRequest,
    responses(
        (status = 200, body = CountLineDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT (the line's), INVALID_STATE (not counting), IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED or INVALID_UOM: `quantity` (0 or more), `unit`"),
    ))]
pub async fn save_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, line)): ApiPath<(Uuid, Uuid)>,
    ApiJson(req): ApiJson<SaveCountLineRequest>,
) -> Result<Json<CountLineDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "stock_counts.save_line",
        &format!("{id}/{line}"),
        &req,
    )?;
    let l = counts::save_line(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        StockCountId::from_uuid(id),
        StockCountLineId::from_uuid(line),
        req.expected_version,
        req.quantity,
        req.unit.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(l.into()))
}

/// Adds found stock (a balance not on the sheet) with its count (`inventory.count.post`): a
/// location and SKU of the count's scope, a recorded batch or a new lot with its expiry.
#[utoipa::path(post, path = "/api/v1/stock-counts/{count_id}/lines", operation_id = "add_stock_count_line", tag = "stock-counts", security(("bearer" = [])),
    params(("count_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = FoundLineRequest,
    responses(
        (status = 201, body = CountLineDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "COUNT_LINE_EXISTS (already a line: count it there), INVALID_STATE (not counting), IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `location_id`/`sku_id` (outside the scope), `batch_id`, `lot_number`, `expiry` (differs from the recorded lot), `bucket` (an expired batch is counted as expired), `quantity`, `unit`"),
    ))]
pub async fn add_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<FoundLineRequest>,
) -> Result<(StatusCode, Json<CountLineDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "stock_counts.add_line",
        &id.to_string(),
        &req,
    )?;
    let l = counts::add_line(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        StockCountId::from_uuid(id),
        &FoundInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(l.into())))
}

/// Submits the count for review (`inventory.count.post`): every line needs a count.
#[utoipa::path(post, path = "/api/v1/stock-counts/{count_id}/submit", operation_id = "submit_stock_count", tag = "stock-counts", security(("bearer" = [])),
    params(("count_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CountVersionRequest,
    responses(
        (status = 200, body = StockCountDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "COUNT_INCOMPLETE (lines without a count), VERSION_CONFLICT, INVALID_STATE, IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn submit(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CountVersionRequest>,
) -> Result<Json<StockCountDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "stock_counts.submit", &id.to_string(), &req)?;
    let c = counts::submit(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        StockCountId::from_uuid(id),
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(dto(&p, c)))
}

/// Sends lines back for a blind recount (`inventory.count.approve`, never a counter or the
/// submitter): the count is counting again; earlier counts stay in each line's history.
#[utoipa::path(post, path = "/api/v1/stock-counts/{count_id}/recount", operation_id = "recount_stock_count", tag = "stock-counts", security(("bearer" = [])),
    params(("count_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = RecountRequest,
    responses(
        (status = 200, body = StockCountDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not submitted), IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `line_ids`"),
    ))]
pub async fn recount(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<RecountRequest>,
) -> Result<Json<StockCountDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "stock_counts.recount",
        &id.to_string(),
        &req,
    )?;
    let lines: Vec<StockCountLineId> = req
        .line_ids
        .iter()
        .copied()
        .map(StockCountLineId::from_uuid)
        .collect();
    let c = counts::recount(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        StockCountId::from_uuid(id),
        req.expected_version,
        &lines,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(dto(&p, c)))
}

/// Approves a submitted count (`inventory.count.approve`, never a counter or the submitter):
/// the variances post as `count` postings of at most 500 lines, with one Stock journal entry
/// at average cost (losses Dr 5150 / Cr 1200, gains the reverse), in one transaction.
#[utoipa::path(post, path = "/api/v1/stock-counts/{count_id}/approve", operation_id = "approve_stock_count", tag = "stock-counts", security(("bearer" = [])),
    params(("count_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ApproveCountRequest,
    responses(
        (status = 200, body = StockCountDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "RESERVED_SHORTFALL (names the lines and orders), INSUFFICIENT_STOCK, PERIOD_CLOSED, STOCK_COUNT_ACCOUNTS, ENTRY_RULES, VERSION_CONFLICT, INVALID_STATE, IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `lines.<line_no>.reason` (a variance without a reason), `lines[i].line_id`"),
    ))]
pub async fn approve(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ApproveCountRequest>,
) -> Result<Json<StockCountDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "stock_counts.approve",
        &id.to_string(),
        &req,
    )?;
    let c = counts::approve(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        StockCountId::from_uuid(id),
        req.expected_version,
        req.reason.as_deref(),
        &req.overrides(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(dto(&p, c)))
}

/// Cancels an open count with a reason (`inventory.count.approve`): nothing posts and the
/// freeze ends.
#[utoipa::path(post, path = "/api/v1/stock-counts/{count_id}/cancel", operation_id = "cancel_stock_count", tag = "stock-counts", security(("bearer" = [])),
    params(("count_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CountReasonRequest,
    responses(
        (status = 200, body = StockCountDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn cancel(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CountReasonRequest>,
) -> Result<Json<StockCountDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "stock_counts.cancel", &id.to_string(), &req)?;
    let c = counts::cancel(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        StockCountId::from_uuid(id),
        req.expected_version,
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(dto(&p, c)))
}

/// Lifts an open count's freeze early with a reason (`inventory.count.approve`): other
/// postings may change its scope again.
#[utoipa::path(post, path = "/api/v1/stock-counts/{count_id}/lift-freeze", operation_id = "lift_stock_count_freeze", tag = "stock-counts", security(("bearer" = [])),
    params(("count_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CountReasonRequest,
    responses(
        (status = 200, body = StockCountDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not frozen, or not open), IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn lift_freeze(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CountReasonRequest>,
) -> Result<Json<StockCountDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "stock_counts.lift_freeze",
        &id.to_string(),
        &req,
    )?;
    let c = counts::lift_freeze(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        StockCountId::from_uuid(id),
        req.expected_version,
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(dto(&p, c)))
}
