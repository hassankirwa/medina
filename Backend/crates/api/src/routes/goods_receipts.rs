//! Goods receipt routes (increment 7.3, ADR 0013): record what arrived against an issued
//! purchase order, then post it into quarantine; a verifier then releases or holds it (7.4).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::receiving::{GoodsReceipt, ReceiptFilter};
use medina_application::receiving::{self, QualityInput, ReceiptEdit, ReceiptInput};
use medina_domain::shared::ids::{BranchId, GoodsReceiptId, PurchaseOrderId};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::receiving::{
    GoodsReceiptDto, GoodsReceiptPage, GoodsReceiptPatch, GoodsReceiptRequest, QualityDecisionDto,
    QualityDecisionList, QualityDecisionRequest, ReceiptStatusDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// One receipt as returned, with the names it points at.
async fn named(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    receipt: GoodsReceipt,
) -> Result<GoodsReceiptDto, ApiError> {
    let names = names::for_receipts(&state.directory, p, std::slice::from_ref(&receipt))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(GoodsReceiptDto::named(receipt, &names))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReceiptQuery {
    pub purchase_order_id: Option<Uuid>,
    pub status: Option<ReceiptStatusDto>,
    /// The receiving site.
    pub branch_id: Option<Uuid>,
    /// `true`: posted receipts with stock still in quarantine (the verifier's queue);
    /// `false`: posted receipts with none left.
    pub awaiting_release: Option<bool>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// Goods receipts, newest first. Requires `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/goods-receipts", operation_id = "list_goods_receipts", tag = "procurement", security(("bearer" = [])),
    params(ReceiptQuery),
    responses(
        (status = 200, body = GoodsReceiptPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ReceiptQuery>,
) -> Result<Json<GoodsReceiptPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = ReceiptFilter {
        order: q.purchase_order_id.map(PurchaseOrderId::from_uuid),
        status: q.status.map(Into::into),
        branch: q.branch_id.map(BranchId::from_uuid),
        awaiting_release: q.awaiting_release,
    };
    let result = receiving::list_receipts(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    let names = names::for_receipts(&state.directory, &p, &result.items)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(GoodsReceiptPage {
        items: result
            .items
            .into_iter()
            .map(|r| GoodsReceiptDto::named(r, &names))
            .collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Records a draft receipt against an issued purchase order. Requires
/// `inventory.receive.post` at the order's receiving site and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/goods-receipts", operation_id = "create_goods_receipt", tag = "procurement", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = GoodsReceiptRequest,
    responses(
        (status = 201, body = GoodsReceiptDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The purchase order is not found"),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (the order is not issued), OVER_RECEIPT, DUPLICATE_DOCUMENT or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field: the location, the date, an order line, a lot or expiry"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<GoodsReceiptRequest>,
) -> Result<(StatusCode, Json<GoodsReceiptDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "procurement.goods_receipt.create", "", &req)?;
    let receipt = receiving::create_receipt(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &ReceiptInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(named(&state, &ctx, &p, receipt).await?),
    ))
}

/// One receipt with its lines. Requires `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/goods-receipts/{receipt_id}", operation_id = "get_goods_receipt", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path)),
    responses(
        (status = 200, body = GoodsReceiptDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<GoodsReceiptDto>, ApiError> {
    let receipt = receiving::get_receipt(&state.directory, &p, GoodsReceiptId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, receipt).await?))
}

/// Edits a draft receipt. Requires `inventory.receive.post` at its site.
#[utoipa::path(patch, path = "/api/v1/goods-receipts/{receipt_id}", operation_id = "update_goods_receipt", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path)),
    request_body = GoodsReceiptPatch,
    responses(
        (status = 200, body = GoodsReceiptDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (posted), OVER_RECEIPT or DUPLICATE_DOCUMENT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<GoodsReceiptPatch>,
) -> Result<Json<GoodsReceiptDto>, ApiError> {
    let receipt = receiving::update_receipt(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        GoodsReceiptId::from_uuid(id),
        req.expected_version,
        &ReceiptEdit::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, receipt).await?))
}

/// No body is needed to post a receipt.
#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PostReceiptRequest {}

/// Posts a draft receipt: everything goes into quarantine at its location through one ledger
/// receipt, the order's received quantities and status move, all in one transaction.
/// Requires `inventory.receive.post` at the site and an `Idempotency-Key`; a receipt posts
/// once.
#[utoipa::path(post, path = "/api/v1/goods-receipts/{receipt_id}/post", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = PostReceiptRequest,
    responses(
        (status = 200, body = GoodsReceiptDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (posted already, or the order is no longer issued), OVER_RECEIPT, UNIT_CHANGED, BATCH_MISMATCH (a lot already recorded with another expiry) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn post(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PostReceiptRequest>,
) -> Result<Json<GoodsReceiptDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.goods_receipt.post",
        &id.to_string(),
        &req,
    )?;
    let receipt = receiving::post_receipt(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        GoodsReceiptId::from_uuid(id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, receipt).await?))
}

/// Releases part of a posted receipt line to `available`, or holds it as `damaged` or
/// `expired` with a reason: one ledger bucket move out of quarantine. Requires
/// `inventory.quality.release` at the receipt's site and an `Idempotency-Key`; the person who
/// posted the receipt is refused. Released plus held never exceeds what the line received.
#[utoipa::path(post, path = "/api/v1/goods-receipts/{receipt_id}/lines/{line_no}/decisions", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path), ("line_no" = i16, Path), ("Idempotency-Key" = String, Header)),
    request_body = QualityDecisionRequest,
    responses(
        (status = 201, body = QualityDecisionDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, or SELF_APPROVAL: you posted this receipt"),
        (status = 404, body = ErrorBody, description = "The receipt or its line is not found"),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (not posted), OVER_RELEASE, INSUFFICIENT_STOCK, BATCH_EXPIRED (an expired batch is held, not released) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: quantity, unit_code, bucket or reason"),
    ))]
pub async fn decide(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, line_no)): ApiPath<(Uuid, i16)>,
    ApiJson(req): ApiJson<QualityDecisionRequest>,
) -> Result<(StatusCode, Json<QualityDecisionDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.quality_decision.create",
        &format!("{id}/{line_no}"),
        &req,
    )?;
    let decision = receiving::decide_quality(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        GoodsReceiptId::from_uuid(id),
        line_no,
        &QualityInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names::for_decisions(&state.directory, &p, std::slice::from_ref(&decision))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(QualityDecisionDto::named(decision, &names)),
    ))
}

/// A receipt's releases and holds, oldest first. Requires `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/goods-receipts/{receipt_id}/decisions", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path)),
    responses(
        (status = 200, body = QualityDecisionList),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn decisions(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<QualityDecisionList>, ApiError> {
    let items = receiving::list_decisions(&state.directory, &p, GoodsReceiptId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    let names = names::for_decisions(&state.directory, &p, &items)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(QualityDecisionList {
        items: items
            .into_iter()
            .map(|d| QualityDecisionDto::named(d, &names))
            .collect(),
    }))
}
