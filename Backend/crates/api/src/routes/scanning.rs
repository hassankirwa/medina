//! Products and scanning (warehouse plan Phase 3).
//!
//! - Product handling (controlled, look-alike, slow mover, storage limits): read with
//!   `catalogue.read`, written with `warehouse.products.flag`.
//! - SKU pack levels: read with `catalogue.read`, written with `catalogue.draft`.
//! - Gaps report: `catalogue.read`.
//! - Scans: any stock or label permission at the site identifies; `warehouse.stock.move`
//!   moves. Every scan takes an `Idempotency-Key`: the same scan sent twice is recorded once
//!   and moves stock once. A refused scan is still recorded and answers 200 with
//!   `accepted: false` and the reason.

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use medina_application::scanning::{self, HandlingInput, ScanInput, pack_level_values};
use medina_domain::scanning::{ScanAction, ScanEntry};
use medina_domain::shared::ids::{BranchId, LocationId, ProductId, SkuId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::scanning::{
    GapReportDto, ProductHandlingDto, ProductHandlingRequest, ScanActionDto, ScanEntryDto,
    ScanRequestDto, ScanResultDto, SkuPackLevelsDto, SkuPackLevelsRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// A product's warehouse facts.
#[utoipa::path(get, path = "/api/v1/products/{product_id}/handling", operation_id = "get_product_handling", tag = "warehouse", security(("bearer" = [])),
    params(("product_id" = Uuid, Path)),
    responses((status = 200, body = ProductHandlingDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_handling(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ProductHandlingDto>, ApiError> {
    scanning::get_handling(&state.directory, &p, ProductId::from_uuid(id))
        .await
        .map(|h| Json(h.into()))
        .map_err(|e| ctx.err(e))
}

/// Replaces a product's warehouse facts. The pharmacist decides `is_controlled` (D22); Medina
/// never fills in temperature limits.
#[utoipa::path(put, path = "/api/v1/products/{product_id}/handling", operation_id = "write_product_handling", tag = "warehouse", security(("bearer" = [])),
    params(("product_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ProductHandlingRequest,
    responses((status = 200, body = ProductHandlingDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn write_handling(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ProductHandlingRequest>,
) -> Result<Json<ProductHandlingDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "products.handling.write",
        &id.to_string(),
        &req,
    )?;
    let input = HandlingInput {
        is_controlled: req.is_controlled,
        storage_min_tenths_c: req.storage_min_tenths_c,
        storage_max_tenths_c: req.storage_max_tenths_c,
        lookalike_group: req.lookalike_group,
        slow_mover: req.slow_mover,
    };
    scanning::write_handling(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        ProductId::from_uuid(id),
        req.expected_version,
        &input,
    )
    .await
    .map(|h| Json(h.into()))
    .map_err(|e| ctx.err(e))
}

/// A SKU's pack, case and pallet, with each level's GTIN and pack count.
#[utoipa::path(get, path = "/api/v1/skus/{sku_id}/pack-levels", operation_id = "get_sku_pack_levels", tag = "warehouse", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path)),
    responses((status = 200, body = SkuPackLevelsDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_pack_levels(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<SkuPackLevelsDto>, ApiError> {
    scanning::get_pack_levels(&state.directory, &p, SkuId::from_uuid(id))
        .await
        .map(|l| Json(l.into()))
        .map_err(|e| ctx.err(e))
}

/// Says which of the SKU's approved units is its pack, case and pallet.
#[utoipa::path(put, path = "/api/v1/skus/{sku_id}/pack-levels", operation_id = "write_sku_pack_levels", tag = "warehouse", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = SkuPackLevelsRequest,
    responses((status = 200, body = SkuPackLevelsDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn write_pack_levels(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<SkuPackLevelsRequest>,
) -> Result<Json<SkuPackLevelsDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "skus.pack_levels.write",
        &id.to_string(),
        &req,
    )?;
    let values = pack_level_values(
        &req.pack_unit,
        req.case_unit.as_deref(),
        req.pallet_unit.as_deref(),
    )
    .map_err(|e| ctx.err(e))?;
    scanning::write_pack_levels(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        SkuId::from_uuid(id),
        req.expected_version,
        &values,
    )
    .await
    .map(|l| Json(l.into()))
    .map_err(|e| ctx.err(e))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct GapQuery {
    /// Only SKUs missing this: `pack_level`, `pack_gtin`, `case_size`, `controlled_flag` or
    /// `temperature_limits`.
    pub missing: Option<String>,
}

/// Approved SKUs missing a GTIN, a case size or the pharmacist's flags (plan 15, Phase 3).
#[utoipa::path(get, path = "/api/v1/warehouse/product-gaps", operation_id = "product_gaps", tag = "warehouse", security(("bearer" = [])),
    params(GapQuery),
    responses((status = 200, body = GapReportDto), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn gaps(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<GapQuery>,
) -> Result<Json<GapReportDto>, ApiError> {
    scanning::gaps(&state.directory, &p, q.missing.as_deref())
        .await
        .map(|r| Json(r.into()))
        .map_err(|e| ctx.err(e))
}

/// Records a scan: what the code is (product, lot, expiry, serial, pallet or location) and,
/// for a move, the bin move it made. An expired pack is refused for every action.
#[utoipa::path(post, path = "/api/v1/scans", operation_id = "record_scan", tag = "warehouse", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header, description = "One per scan: a retry with the same key returns the first answer")),
    request_body = ScanRequestDto,
    responses((status = 200, body = ScanResultDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn scan(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<ScanRequestDto>,
) -> Result<Json<ScanResultDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "warehouse.scan",
        &req.branch_id.to_string(),
        &req,
    )?;
    let input = ScanInput {
        branch: BranchId::from_uuid(req.branch_id),
        raw: req.raw,
        entry: match req.entry {
            ScanEntryDto::Scanned => ScanEntry::Scanned,
            ScanEntryDto::Typed => ScanEntry::Typed,
        },
        action: match req.action {
            ScanActionDto::Identify => ScanAction::Identify,
            ScanActionDto::Move => ScanAction::Move,
        },
        device: req.device,
        from_location: req.from_location_id.map(LocationId::from_uuid),
        to_location: req.to_location_id.map(LocationId::from_uuid),
        quantity: req.quantity,
        bucket: req.bucket.map(Into::into),
    };
    scanning::scan(&state.directory, &p, ctx.request_id.clone(), key, &input)
        .await
        .map(|r| Json(r.into()))
        .map_err(|e| ctx.err(e))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RecentScanQuery {
    /// 1-200; 50 when left out.
    pub limit: Option<i64>,
}

/// The site's recent scans, newest first.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/scans", operation_id = "list_scans", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), RecentScanQuery),
    responses((status = 200, body = Vec<ScanResultDto>), (status = 403, body = ErrorBody)))]
pub async fn recent(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<RecentScanQuery>,
) -> Result<Json<Vec<ScanResultDto>>, ApiError> {
    scanning::recent(&state.directory, &p, BranchId::from_uuid(id), q.limit)
        .await
        .map(|r| Json(r.into_iter().map(Into::into).collect()))
        .map_err(|e| ctx.err(e))
}
