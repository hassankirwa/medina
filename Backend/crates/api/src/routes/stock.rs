//! Stock ledger routes (increment 3.3, ADR 0012): a site's balances, postings and
//! reconciliation; reasoned adjustments and reversals.
//!
//! Receipts, issues and bucket moves are posted by their workflows (goods receiving, sales
//! dispatch, quality release), not here.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::inventory::{self, posting_view};
use medina_application::ports::inventory::{BalanceFilter, PostingFilter};
use medina_application::products;
use medina_domain::shared::ids::{BranchId, LocationId, PostingId, SkuId};
use serde::Deserialize;
use time::{Date, OffsetDateTime};
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::inventory::{
    AdjustmentRequest, BalanceDto, BalancePage, InventoryOverviewDto, PostingDto, PostingKindDto,
    PostingPage, ReconciliationDto, ReversalRequest, StockBucketDto, balance_cursor,
    parse_balance_cursor,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BalanceQuery {
    pub sku_id: Option<Uuid>,
    pub location_id: Option<Uuid>,
    pub bucket: Option<StockBucketDto>,
    /// Also rows at zero (stock that was there and is gone). Default false.
    pub include_empty: Option<bool>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<String>,
}

/// A site's stock on hand by SKU, location, batch and bucket, in base units. Requires
/// `inventory.stock.read` at the site; lot numbers and expiry dates also need
/// `inventory.batch.read` (otherwise `batch` is null). `usable` is what can be sold:
/// `available` stock of a batch not expired at the site's local date.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/stock/balances", tag = "stock", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), BalanceQuery),
    responses(
        (status = 200, body = BalancePage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The branch does not exist or is outside the caller's branches"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn balances(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(branch_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<BalanceQuery>,
) -> Result<Json<BalancePage>, ApiError> {
    let after = q
        .after
        .as_deref()
        .map(|raw| {
            parse_balance_cursor(raw).ok_or_else(|| {
                ApiError::validation(&ctx, "after", "must be a next_cursor from this endpoint")
            })
        })
        .transpose()?;
    let filter = BalanceFilter {
        sku: q.sku_id.map(SkuId::from_uuid),
        location: q.location_id.map(LocationId::from_uuid),
        bucket: q.bucket.map(Into::into),
        include_empty: q.include_empty.unwrap_or(false),
    };
    let page = inventory::list_balances(
        &state.directory,
        &p,
        BranchId::from_uuid(branch_id),
        &filter,
        after,
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(BalancePage {
        items: page
            .items
            .into_iter()
            .map(|b| BalanceDto::new(b, page.view))
            .collect(),
        next_cursor: page.next.map(balance_cursor),
    }))
}

fn day(ctx: &RequestContext, field: &str, raw: Option<&str>) -> Result<Option<Date>, ApiError> {
    match raw.map(str::trim).filter(|d| !d.is_empty()) {
        None => Ok(None),
        Some(d) => medina_application::credit::parse_date(d)
            .map(Some)
            .ok_or_else(|| ApiError::validation(ctx, field, "must be a date such as 2027-01-15")),
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PostingQuery {
    pub kind: Option<PostingKindDto>,
    /// Only postings with an entry for this SKU.
    pub sku_id: Option<Uuid>,
    /// Posted on or after this date (YYYY-MM-DD, the site's local date).
    pub from: Option<String>,
    /// Posted on or before this date (YYYY-MM-DD, the site's local date).
    pub to: Option<String>,
    /// Only postings of this source document kind, e.g. `goods_receipt`, `stock_adjustment`,
    /// `transfer`.
    pub source_type: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_before` from the previous page: postings numbered below it.
    pub before: Option<i64>,
}

/// A site's postings, newest first (by the site's sequence number), without their lines but
/// with the SKUs they moved (up to 3 named, and the count). Filters combine; `next_before`
/// continues the same filtered list. Requires `inventory.stock.read` at the site.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/stock/postings", tag = "stock", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), PostingQuery),
    responses(
        (status = 200, body = PostingPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn postings(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(branch_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<PostingQuery>,
) -> Result<Json<PostingPage>, ApiError> {
    let filter = PostingFilter {
        kind: q.kind.map(Into::into),
        sku: q.sku_id.map(SkuId::from_uuid),
        from: day(&ctx, "from", q.from.as_deref())?,
        to: day(&ctx, "to", q.to.as_deref())?,
        source_type: q
            .source_type
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned),
    };
    let page = inventory::list_postings(
        &state.directory,
        &p,
        BranchId::from_uuid(branch_id),
        &filter,
        q.before,
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(PostingPage {
        items: page.items.into_iter().map(Into::into).collect(),
        next_before: page.next_before,
    }))
}

/// Compares every balance at the site with the sum of its ledger entries. `balanced` is
/// false only if something wrote around the ledger; report it. Requires
/// `inventory.stock.read` at the site.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/stock/reconciliation", tag = "stock", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    responses(
        (status = 200, body = ReconciliationDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn reconciliation(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(branch_id): ApiPath<Uuid>,
) -> Result<Json<ReconciliationDto>, ApiError> {
    let differences = inventory::reconcile(&state.directory, &p, BranchId::from_uuid(branch_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ReconciliationDto {
        branch_id,
        balanced: differences.is_empty(),
        differences: differences.into_iter().map(Into::into).collect(),
        checked_at: OffsetDateTime::now_utc(),
    }))
}

/// Posts a reasoned correction at the site: each line adds to or takes from one balance
/// (any bucket), in the SKU's base unit or an approved unit. Requires
/// `inventory.adjust.post` at the site and an `Idempotency-Key`; a retry with the same key
/// and body returns the same posting. Stock is taken only from recorded batches, and never
/// below zero.
#[utoipa::path(post, path = "/api/v1/branches/{branch_id}/stock/adjustments", tag = "stock", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = AdjustmentRequest,
    responses(
        (status = 201, body = PostingDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The branch, or a location, SKU or batch of a line, is not found in the caller's organization"),
        (status = 409, body = ErrorBody, description = "INSUFFICIENT_STOCK, BATCH_EXPIRED, BATCH_MISMATCH, UNVERIFIED_SKU or IDEMPOTENCY_CONFLICT, naming the line"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED, INVALID_UOM or QUANTITY_PRECISION, naming the field"),
    ))]
pub async fn adjust(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(branch_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<AdjustmentRequest>,
) -> Result<(StatusCode, Json<PostingDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "inventory.adjustment",
        &branch_id.to_string(),
        &req,
    )?;
    let lines = req
        .lines()
        .map_err(|fields| ctx.err(medina_application::AppError::Validation(fields)))?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let posting = inventory::post_adjustment(
        &state.directory,
        &p,
        &meta,
        BranchId::from_uuid(branch_id),
        Some(req.reason),
        lines,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let view = posting_view(&p, &posting);
    Ok((StatusCode::CREATED, Json(PostingDto::new(posting, view))))
}

/// One posting with its lines. Requires `inventory.stock.read` at its site; lot numbers and
/// expiry dates also need `inventory.batch.read`.
#[utoipa::path(get, path = "/api/v1/stock/postings/{posting_id}", tag = "stock", security(("bearer" = [])),
    params(("posting_id" = Uuid, Path)),
    responses(
        (status = 200, body = PostingDto),
        (status = 404, body = ErrorBody, description = "Not found, or at a site the caller cannot read"),
    ))]
pub async fn posting(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(posting_id): ApiPath<Uuid>,
) -> Result<Json<PostingDto>, ApiError> {
    let posting = inventory::get_posting(&state.directory, &p, PostingId::from_uuid(posting_id))
        .await
        .map_err(|e| ctx.err(e))?;
    let view = posting_view(&p, &posting);
    Ok(Json(PostingDto::new(posting, view)))
}

/// Posts the exact negation of a posting, with a reason. A posting is reversed at most once,
/// and a reversal is never reversed (post an adjustment instead). Requires
/// `inventory.adjust.post` at its site and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/stock/postings/{posting_id}/reverse", tag = "stock", security(("bearer" = [])),
    params(("posting_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReversalRequest,
    responses(
        (status = 201, body = PostingDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "ALREADY_REVERSED, INSUFFICIENT_STOCK (the stock it added is gone), BATCH_EXPIRED, INVALID_STATE (a reversal) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "A reason is required"),
    ))]
pub async fn reverse(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(posting_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ReversalRequest>,
) -> Result<(StatusCode, Json<PostingDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "inventory.reversal",
        &posting_id.to_string(),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let posting = inventory::reverse_posting(
        &state.directory,
        &p,
        &meta,
        PostingId::from_uuid(posting_id),
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let view = posting_view(&p, &posting);
    Ok((StatusCode::CREATED, Json(PostingDto::new(posting, view))))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct InventoryOverviewQuery {
    /// This branch only (default: every branch where the caller reads stock).
    pub branch_id: Option<Uuid>,
}

/// Figures for the inventory module's overview: the stock figures of the catalogue overview
/// (below reorder, out of stock, expiry and quarantine batches, value at cost), SKUs in stock
/// and reserved, damaged batches, open transfers in and out, and recent ledger activity.
/// Requires `inventory.stock.read` (not `catalogue.read`): at the branch asked for, or
/// covering every branch where the caller holds it. Batch figures need
/// `inventory.batch.read` (null without it anywhere); value at cost needs `pricing.manage`
/// or `pricing.approve` (BD-43).
#[utoipa::path(get, path = "/api/v1/inventory/overview", operation_id = "get_inventory_overview", tag = "inventory", security(("bearer" = [])),
    params(InventoryOverviewQuery),
    responses(
        (status = 200, body = InventoryOverviewDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "`branch_id` is outside the caller's branches"),
    ))]
pub async fn inventory_overview(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<InventoryOverviewQuery>,
) -> Result<Json<InventoryOverviewDto>, ApiError> {
    let overview =
        products::inventory_overview(&state.directory, &p, q.branch_id.map(BranchId::from_uuid))
            .await
            .map_err(|e| ctx.err(e))?;
    Ok(Json(overview.into()))
}
