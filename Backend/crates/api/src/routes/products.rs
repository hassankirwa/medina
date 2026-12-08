//! Products module routes, phase 1 (product owner, 2026-12-05): categories and product
//! profiles (BD-41: no approval step for profile edits yet), reorder rules per SKU and
//! branch, the catalogue with stock and its overview, batches with expiry, and a SKU's stock
//! by branch and movements. Phase 2 adds wholesale prices and value at cost (BD-43).

use std::str::FromStr;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::ports::products::{BatchFilter, BucketQuantities, ExpiryWindow};
use medina_application::products::{self, ProductQuery};
use medina_domain::catalogue::lifecycle::CatalogueStatus;
use medina_domain::shared::ids::{BranchId, PostingId, ProductCategoryId, ProductId, SkuId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::inventory::StockBucketDto;
use crate::dto::products::{
    BatchStockDto, BatchStockPage, BranchStockDto, ExpiryWindowDto, MovementDto, MovementPage,
    ProductCategoryDto, ProductCategoryList, ProductCategoryRequest, ProductListPage,
    ProductProfileDto, ProductProfileRequest, ProductStockStatusDto, ProductsOverviewDto,
    ReorderRuleDto, ReorderRuleRequest, ScheduleDto, SkuStockByBranch, batch_cursor,
    parse_batch_cursor,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

// ---------------------------------------------------------------------------------------
// Categories
// ---------------------------------------------------------------------------------------

/// The organization's product categories, by name. Requires `catalogue.read`.
#[utoipa::path(get, path = "/api/v1/product-categories", operation_id = "list_product_categories", tag = "products", security(("bearer" = [])),
    responses(
        (status = 200, body = ProductCategoryList),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_categories(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<ProductCategoryList>, ApiError> {
    let items = products::list_categories(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ProductCategoryList {
        items: items.into_iter().map(Into::into).collect(),
    }))
}

/// Adds a category. Requires `catalogue.draft` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/product-categories", operation_id = "create_product_category", tag = "products", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = ProductCategoryRequest,
    responses(
        (status = 201, body = ProductCategoryDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "DUPLICATE_NAME (the name, case aside, is taken) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn create_category(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<ProductCategoryRequest>,
) -> Result<(StatusCode, Json<ProductCategoryDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "products.category.create", "", &req)?;
    let category =
        products::create_category(&state.directory, &p, ctx.request_id.clone(), key, &req.name)
            .await
            .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(category.into())))
}

// ---------------------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------------------

/// A product's profile. Requires `catalogue.read`; unapproved products are visible only to
/// those who draft or review.
#[utoipa::path(get, path = "/api/v1/products/{product_id}/profile", operation_id = "get_product_profile", tag = "products", security(("bearer" = [])),
    params(("product_id" = Uuid, Path)),
    responses(
        (status = 200, body = ProductProfileDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "Not found, or not visible to the caller"),
    ))]
pub async fn get_profile(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(product_id): ApiPath<Uuid>,
) -> Result<Json<ProductProfileDto>, ApiError> {
    let profile = products::get_profile(&state.directory, &p, ProductId::from_uuid(product_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ProductProfileDto::new(profile, p.user_id.as_uuid())))
}

/// Replaces a product's profile (category, schedule, PPB number, storage, cold chain) while
/// the product is a draft or approved. Requires `catalogue.draft`, an `Idempotency-Key` and
/// `expected_version` (0 before the first write). Audited; no approval step in phase 1
/// (BD-41).
#[utoipa::path(put, path = "/api/v1/products/{product_id}/profile", operation_id = "update_product_profile", tag = "products", security(("bearer" = [])),
    params(("product_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ProductProfileRequest,
    responses(
        (status = 200, body = ProductProfileDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The product, or the category, is not found"),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (product in review or inactive) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_profile(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(product_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ProductProfileRequest>,
) -> Result<Json<ProductProfileDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "products.profile.write",
        &product_id.to_string(),
        &req,
    )?;
    let profile = products::write_profile(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        ProductId::from_uuid(product_id),
        req.expected_version,
        &(&req).into(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(ProductProfileDto::new(profile, p.user_id.as_uuid())))
}

// ---------------------------------------------------------------------------------------
// Catalogue with stock
// ---------------------------------------------------------------------------------------

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ProductListQuery {
    /// `draft`, `in_review`, `approved` or `inactive`; default `approved`. Users with only
    /// `catalogue.read` see approved products only (another status returns an empty page).
    pub status: Option<String>,
    /// Typed text: a word of the name, source wording, brand or an ingredient starting with
    /// it, or a stock code (`SKU-000123`). At most 100 characters.
    pub q: Option<String>,
    pub category_id: Option<Uuid>,
    pub schedule: Option<ScheduleDto>,
    /// Needs `inventory.stock.read`.
    pub stock_status: Option<ProductStockStatusDto>,
    /// Only products holding a batch that expires within 90 days (not yet expired). Needs
    /// `inventory.batch.read`.
    pub expiring: Option<bool>,
    /// Stock at this branch only (default: every branch where the caller reads stock).
    pub branch_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// The catalogue by name with each product's category, schedule, approved SKUs and stock
/// across the caller's branches. Requires `catalogue.read`; stock fields are null without
/// `inventory.stock.read` (and `nearest_expiry` without `inventory.batch.read`). With
/// `pricing.quote`, `pricing.manage` or `pricing.approve`, each SKU and product carries the
/// wholesale price of its default unit; cost and margin need `pricing.manage` or
/// `pricing.approve` (BD-43).
#[utoipa::path(get, path = "/api/v1/products", operation_id = "list_products", tag = "products", security(("bearer" = [])),
    params(ProductListQuery),
    responses(
        (status = 200, body = ProductListPage),
        (status = 403, body = ErrorBody, description = "No `catalogue.read`; or a stock filter without stock access, or `branch_id` without `inventory.stock.read` there"),
        (status = 404, body = ErrorBody, description = "`branch_id` is outside the caller's branches"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ProductListQuery>,
) -> Result<Json<ProductListPage>, ApiError> {
    let status = q
        .status
        .as_deref()
        .map(CatalogueStatus::from_str)
        .transpose()
        .map_err(|e| ctx.err(e.into()))?;
    let query = ProductQuery {
        status,
        text: q.q,
        category: q.category_id.map(ProductCategoryId::from_uuid),
        schedule: q.schedule.map(Into::into),
        stock_status: q.stock_status.map(Into::into),
        expiring: q.expiring.unwrap_or(false),
        branch: q.branch_id.map(BranchId::from_uuid),
        limit: q.limit,
        after: q.after,
    };
    let (page, branches) = products::list_products(&state.directory, &p, &query)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ProductListPage {
        items: page.items.into_iter().map(Into::into).collect(),
        total: page.total,
        next_cursor: page.next_cursor,
        stock_branch_ids: branches.iter().map(BranchId::as_uuid).collect(),
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OverviewQuery {
    /// Stock figures for this branch only (default: every branch where the caller reads
    /// stock).
    pub branch_id: Option<Uuid>,
}

/// Figures for the catalogue's summary cards: active, inactive and prescription products,
/// categories in use; with `inventory.stock.read`, products below reorder level, out of stock
/// or without a SKU, and batches expired, expiring within 30 or 31-90 days, or in quarantine.
/// Requires `catalogue.read`. Stock value at weighted-average cost (and of the expiry cards)
/// needs `pricing.manage` or `pricing.approve` (BD-43).
#[utoipa::path(get, path = "/api/v1/products/overview", operation_id = "get_products_overview", tag = "products", security(("bearer" = [])),
    params(OverviewQuery),
    responses(
        (status = 200, body = ProductsOverviewDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "`branch_id` is outside the caller's branches"),
    ))]
pub async fn overview(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<OverviewQuery>,
) -> Result<Json<ProductsOverviewDto>, ApiError> {
    let (figures, branches) =
        products::overview(&state.directory, &p, q.branch_id.map(BranchId::from_uuid))
            .await
            .map_err(|e| ctx.err(e))?;
    Ok(Json(ProductsOverviewDto::new(figures, branches)))
}

// ---------------------------------------------------------------------------------------
// One SKU: stock by branch, reorder rules, movements
// ---------------------------------------------------------------------------------------

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SkuBranchQuery {
    /// This branch only (default: every branch where the caller reads stock).
    pub branch_id: Option<Uuid>,
}

/// One SKU at every branch where the caller reads stock: quantities by bucket, the reorder
/// rule and the status against it, and whether the caller may change the rule there.
/// Requires `inventory.stock.read`.
#[utoipa::path(get, path = "/api/v1/skus/{sku_id}/stock", operation_id = "get_sku_stock_by_branch", tag = "products", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path), SkuBranchQuery),
    responses(
        (status = 200, body = SkuStockByBranch),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The SKU is not in the caller's organization, or `branch_id` is outside the caller's branches"),
    ))]
pub async fn sku_stock(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(sku_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<SkuBranchQuery>,
) -> Result<Json<SkuStockByBranch>, ApiError> {
    let rows = products::sku_branch_stock(
        &state.directory,
        &p,
        SkuId::from_uuid(sku_id),
        q.branch_id.map(BranchId::from_uuid),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let total = rows
        .iter()
        .fold(BucketQuantities::default(), |t, (r, _)| BucketQuantities {
            usable: t.usable + r.quantities.usable,
            available: t.available + r.quantities.available,
            quarantine: t.quarantine + r.quantities.quarantine,
            damaged: t.damaged + r.quantities.damaged,
            expired: t.expired + r.quantities.expired,
            reserved: t.reserved + r.quantities.reserved,
        });
    Ok(Json(SkuStockByBranch {
        sku_id,
        branches: rows
            .into_iter()
            .map(|(r, manage)| BranchStockDto::new(r, manage))
            .collect(),
        total: total.into(),
    }))
}

/// Sets a SKU's reorder level and maximum at a branch, in base units. Requires
/// `inventory.rules.manage` at the branch, an `Idempotency-Key` and `expected_version` (0
/// for a new rule). Audited.
#[utoipa::path(put, path = "/api/v1/skus/{sku_id}/reorder-rules/{branch_id}", operation_id = "set_reorder_rule", tag = "products", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path), ("branch_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReorderRuleRequest,
    responses(
        (status = 200, body = ReorderRuleDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The SKU or branch is not found in the caller's scope"),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (inactive SKU) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "`reorder_at` below 0, or `max` not above it"),
    ))]
pub async fn set_rule(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((sku_id, branch_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(req): ApiJson<ReorderRuleRequest>,
) -> Result<Json<ReorderRuleDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "products.reorder_rule.set",
        &format!("{sku_id}/{branch_id}"),
        &req,
    )?;
    let rule = products::set_rule(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BranchId::from_uuid(branch_id),
        SkuId::from_uuid(sku_id),
        req.expected_version,
        req.reorder_at,
        req.max,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(rule.into()))
}

#[derive(Debug, Deserialize, IntoParams, serde::Serialize)]
#[into_params(parameter_in = Query)]
pub struct RemoveRuleQuery {
    /// The rule's `version` you last read.
    pub expected_version: i32,
}

/// Removes a SKU's reorder rule at a branch. Requires `inventory.rules.manage` at the
/// branch, an `Idempotency-Key` and `expected_version`. Audited.
#[utoipa::path(delete, path = "/api/v1/skus/{sku_id}/reorder-rules/{branch_id}", operation_id = "remove_reorder_rule", tag = "products", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path), ("branch_id" = Uuid, Path), RemoveRuleQuery, ("Idempotency-Key" = String, Header)),
    responses(
        (status = 204, description = "Removed"),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "No rule, or the SKU or branch is not found in the caller's scope"),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn remove_rule(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((sku_id, branch_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(q): ApiQuery<RemoveRuleQuery>,
) -> Result<StatusCode, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "products.reorder_rule.remove",
        &format!("{sku_id}/{branch_id}"),
        &q,
    )?;
    products::remove_rule(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BranchId::from_uuid(branch_id),
        SkuId::from_uuid(sku_id),
        q.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MovementQuery {
    /// This branch only (default: every branch where the caller reads stock).
    pub branch_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_before` from the previous page.
    pub before: Option<Uuid>,
}

/// Postings that moved one SKU across the caller's stock branches, newest first, with their
/// lines for that SKU. Requires `inventory.stock.read`; lot numbers and expiry also need
/// `inventory.batch.read` at the posting's branch.
#[utoipa::path(get, path = "/api/v1/skus/{sku_id}/movements", operation_id = "list_sku_movements", tag = "products", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path), MovementQuery),
    responses(
        (status = 200, body = MovementPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn movements(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(sku_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<MovementQuery>,
) -> Result<Json<MovementPage>, ApiError> {
    let page = products::sku_movements(
        &state.directory,
        &p,
        SkuId::from_uuid(sku_id),
        q.branch_id.map(BranchId::from_uuid),
        q.before.map(PostingId::from_uuid),
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let batches = page.batch_branches;
    Ok(Json(MovementPage {
        items: page
            .items
            .into_iter()
            .map(|m| {
                let detail = batches.contains(&m.branch_id);
                MovementDto::new(m, detail)
            })
            .collect(),
        next_before: page.next_before.map(|p| p.as_uuid()),
    }))
}

// ---------------------------------------------------------------------------------------
// Batches and expiry
// ---------------------------------------------------------------------------------------

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BatchQuery {
    /// This branch only (default: every branch where the caller reads stock and batches).
    pub branch_id: Option<Uuid>,
    pub sku_id: Option<Uuid>,
    pub product_id: Option<Uuid>,
    /// Days to expiry at the branch's local date.
    pub expiry: Option<ExpiryWindowDto>,
    /// Only rows holding stock in this bucket (`quarantine` for the quarantine card).
    pub bucket: Option<StockBucketDto>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<String>,
}

/// Batches with stock, one row per batch and location, soonest expiry first, with quantity
/// per bucket and days left. Requires `inventory.stock.read` and `inventory.batch.read` (at
/// each branch shown). Value at weighted-average cost needs `pricing.manage` or
/// `pricing.approve` (BD-43), null otherwise.
#[utoipa::path(get, path = "/api/v1/stock/batches", operation_id = "list_stock_batches", tag = "products", security(("bearer" = [])),
    params(BatchQuery),
    responses(
        (status = 200, body = BatchStockPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "`branch_id` is outside the caller's branches"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn batches(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<BatchQuery>,
) -> Result<Json<BatchStockPage>, ApiError> {
    let after = q
        .after
        .as_deref()
        .map(|raw| {
            parse_batch_cursor(raw).ok_or_else(|| {
                ApiError::validation(&ctx, "after", "must be a next_cursor from this endpoint")
            })
        })
        .transpose()?;
    let filter = BatchFilter {
        sku: q.sku_id.map(SkuId::from_uuid),
        product: q.product_id.map(ProductId::from_uuid),
        expiry: q.expiry.map(|w| match w {
            ExpiryWindowDto::Expired => ExpiryWindow::Expired,
            ExpiryWindowDto::Within30Days => ExpiryWindow::Within30Days,
            ExpiryWindowDto::Within31To90Days => ExpiryWindow::Within31To90Days,
            ExpiryWindowDto::ShortDated => ExpiryWindow::ShortDated,
        }),
        bucket: q.bucket.map(Into::into),
    };
    let page = products::list_batches(
        &state.directory,
        &p,
        q.branch_id.map(BranchId::from_uuid),
        &filter,
        after,
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(BatchStockPage {
        items: page.items.into_iter().map(BatchStockDto::from).collect(),
        next_cursor: page.next.map(batch_cursor),
    }))
}
