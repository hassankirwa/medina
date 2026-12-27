//! Receiving, quarantine and QA routes (warehouse plan Phase 4, ADR 0020): scan a delivery
//! against a draft receipt, pallets by SSCC, the second count of a controlled delivery, QA
//! reviews a second person confirms, the QA queue and receiving exceptions.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::names::Names;
use medina_application::ports::receiving_qa::{
    QualityReview, QueueLine, ReceivingException, ReceivingState,
};
use medina_application::receiving_qa::{self, ExceptionInput, ReceiveScanInput, ReviewInput};
use medina_domain::shared::ids::{
    BranchId, GoodsReceiptId, LocationId, QualityReviewId, ReceivingExceptionId, SkuId, UserId,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::receiving_qa::{
    CloseReviewRequest, QualityQueue, QualityReviewDto, QualityReviewList, QualityReviewRequest,
    QueueLineDto, ReceiptWitnessDto, ReceiveScanDto, ReceiveScanRequest, ReceivingExceptionDto,
    ReceivingExceptionList, ReceivingStateDto, ReportExceptionRequest, ResolveExceptionRequest,
    WitnessRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// The names of these people, SKUs and locations.
async fn names_for(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    users: Vec<UserId>,
    skus: Vec<SkuId>,
    locations: Vec<LocationId>,
) -> Result<Names, ApiError> {
    names::for_ids(&state.directory, p, users, skus, locations)
        .await
        .map_err(|e| ctx.err(e))
}

fn review_ids(v: &QualityReview, users: &mut Vec<UserId>, skus: &mut Vec<SkuId>) {
    users.push(v.reviewed_by);
    users.extend(v.closed_by);
    skus.push(v.sku_id);
}

fn exception_ids(
    x: &ReceivingException,
    users: &mut Vec<UserId>,
    skus: &mut Vec<SkuId>,
    locations: &mut Vec<LocationId>,
) {
    users.push(x.created_by);
    users.extend(x.resolved_by);
    skus.extend(x.sku_id);
    locations.extend(x.location_id);
}

async fn review_dto(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    v: QualityReview,
) -> Result<QualityReviewDto, ApiError> {
    let (mut users, mut skus) = (Vec::new(), Vec::new());
    review_ids(&v, &mut users, &mut skus);
    let names = names_for(state, ctx, p, users, skus, Vec::new()).await?;
    Ok(QualityReviewDto::named(v, &names))
}

async fn exception_dto(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    x: ReceivingException,
) -> Result<ReceivingExceptionDto, ApiError> {
    let (mut users, mut skus, mut locations) = (Vec::new(), Vec::new(), Vec::new());
    exception_ids(&x, &mut users, &mut skus, &mut locations);
    let names = names_for(state, ctx, p, users, skus, locations).await?;
    Ok(ReceivingExceptionDto::named(x, &names))
}

/// Scan a delivery against a draft receipt. An SSCC opens (or finds) a pallet; a case or pack
/// adds to the line of its order line and lot, so a mixed-lot pallet becomes separate lines.
/// Unknown products, products not on the order and too many are refused and reported for
/// buying; expired goods are refused. A refused scan still answers 200 with `result:
/// "refused"`. Requires `procurement.receive.post` at the receiving site.
#[utoipa::path(post, path = "/api/v1/goods-receipts/{receipt_id}/scans", operation_id = "receive_scan", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReceiveScanRequest,
    responses(
        (status = 200, body = ReceiveScanDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn scan(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ReceiveScanRequest>,
) -> Result<Json<ReceiveScanDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.receive.scan",
        &id.to_string(),
        &req,
    )?;
    let result = receiving_qa::receive_scan(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        GoodsReceiptId::from_uuid(id),
        &ReceiveScanInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let mut names = match &result.receipt {
        Some(r) => names::for_receipts(&state.directory, &p, std::slice::from_ref(r))
            .await
            .map_err(|e| ctx.err(e))?,
        None => Names::default(),
    };
    if let Some(sku) = result.sku_id {
        let extra = names_for(&state, &ctx, &p, Vec::new(), vec![sku], Vec::new()).await?;
        names.skus.extend(extra.skus);
    }
    Ok(Json(ReceiveScanDto::named(result, &names)))
}

/// Everything Phase 4 shows on a receipt: whether the site runs it, each line's cold-chain
/// and controlled flags, the second count, pallets, exceptions and reviews. Requires
/// `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/goods-receipts/{receipt_id}/receiving", operation_id = "receiving_state", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path)),
    responses(
        (status = 200, body = ReceivingStateDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn state(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ReceivingStateDto>, ApiError> {
    let s: ReceivingState =
        receiving_qa::receiving_state(&state.directory, &p, GoodsReceiptId::from_uuid(id))
            .await
            .map_err(|e| ctx.err(e))?;
    let (mut users, mut skus, mut locations) = (Vec::new(), Vec::new(), Vec::new());
    if let Some(w) = &s.witness {
        users.push(w.witnessed_by);
    }
    for h in &s.handling_units {
        locations.extend(h.location_id);
        skus.extend(h.contents.iter().map(|c| c.sku_id));
    }
    for x in &s.exceptions {
        exception_ids(x, &mut users, &mut skus, &mut locations);
    }
    for v in &s.reviews {
        review_ids(v, &mut users, &mut skus);
    }
    let names = names_for(&state, &ctx, &p, users, skus, locations).await?;
    Ok(Json(ReceivingStateDto::named(s, &names)))
}

/// The second count of a controlled delivery, at the draft's version. A site running Phase 4
/// posts a receipt with a controlled line only after it, by someone other than the person
/// who drafted or posts it. Requires `procurement.receive.post` or `inventory.quality.release`
/// at the site.
#[utoipa::path(post, path = "/api/v1/goods-receipts/{receipt_id}/witness", operation_id = "witness_receipt", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = WitnessRequest,
    responses(
        (status = 201, body = ReceiptWitnessDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
    ))]
pub async fn witness(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<WitnessRequest>,
) -> Result<(StatusCode, Json<ReceiptWitnessDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.receive.witness",
        &id.to_string(),
        &req,
    )?;
    let w = receiving_qa::witness_receipt(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        GoodsReceiptId::from_uuid(id),
        req.version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names_for(
        &state,
        &ctx,
        &p,
        vec![w.witnessed_by],
        Vec::new(),
        Vec::new(),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(ReceiptWitnessDto::named(w, &names)),
    ))
}

/// Sign a release or rejection with the QA checklist, for a second person to confirm. The
/// person who drafted or posted the receipt cannot sign. Requires `inventory.quality.release`
/// at the site.
#[utoipa::path(post, path = "/api/v1/goods-receipts/{receipt_id}/quality-reviews", operation_id = "create_quality_review", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = QualityReviewRequest,
    responses(
        (status = 201, body = QualityReviewDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn create_review(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<QualityReviewRequest>,
) -> Result<(StatusCode, Json<QualityReviewDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "inventory.quality_review.create",
        &id.to_string(),
        &req,
    )?;
    let v = receiving_qa::review(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        GoodsReceiptId::from_uuid(id),
        &ReviewInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(review_dto(&state, &ctx, &p, v).await?),
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReviewQuery {
    pub receipt_id: Option<Uuid>,
    /// `pending`, `confirmed`, `refused` or `withdrawn`.
    pub status: Option<String>,
}

/// QA reviews, newest first, at the sites the caller reaches. Requires
/// `inventory.quality.release`, `inventory.quality.confirm` or `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/quality-reviews", operation_id = "list_quality_reviews", tag = "procurement", security(("bearer" = [])),
    params(ReviewQuery),
    responses(
        (status = 200, body = QualityReviewList),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list_reviews(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ReviewQuery>,
) -> Result<Json<QualityReviewList>, ApiError> {
    let found = receiving_qa::reviews(
        &state.directory,
        &p,
        q.receipt_id.map(GoodsReceiptId::from_uuid),
        q.status.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let (mut users, mut skus) = (Vec::new(), Vec::new());
    for v in &found {
        review_ids(v, &mut users, &mut skus);
    }
    let names = names_for(&state, &ctx, &p, users, skus, Vec::new()).await?;
    Ok(Json(QualityReviewList {
        items: found
            .into_iter()
            .map(|v| QualityReviewDto::named(v, &names))
            .collect(),
    }))
}

#[utoipa::path(get, path = "/api/v1/quality-reviews/{review_id}", operation_id = "get_quality_review", tag = "procurement", security(("bearer" = [])),
    params(("review_id" = Uuid, Path)),
    responses(
        (status = 200, body = QualityReviewDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_review(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<QualityReviewDto>, ApiError> {
    let v = receiving_qa::get_review(&state.directory, &p, QualityReviewId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(review_dto(&state, &ctx, &p, v).await?))
}

async fn close(
    state: AppState,
    ctx: RequestContext,
    p: Principal,
    headers: HeaderMap,
    id: Uuid,
    req: CloseReviewRequest,
    action: &str,
) -> Result<Json<QualityReviewDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        &format!("inventory.quality_review.{action}"),
        &id.to_string(),
        &req,
    )?;
    let v = receiving_qa::close_review(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        QualityReviewId::from_uuid(id),
        req.version,
        action,
        req.note.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(review_dto(&state, &ctx, &p, v).await?))
}

/// Confirm a waiting review as the second person: the stock moves. The signer, and the
/// people who drafted or posted the receipt, cannot confirm. Requires
/// `inventory.quality.confirm` at the site.
#[utoipa::path(post, path = "/api/v1/quality-reviews/{review_id}/confirm", operation_id = "confirm_quality_review", tag = "procurement", security(("bearer" = [])),
    params(("review_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CloseReviewRequest,
    responses(
        (status = 200, body = QualityReviewDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn confirm_review(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CloseReviewRequest>,
) -> Result<Json<QualityReviewDto>, ApiError> {
    close(state, ctx, p, headers, id, req, "confirm").await
}

/// Refuse a waiting review, saying why (`note`). Requires `inventory.quality.confirm` at the
/// site.
#[utoipa::path(post, path = "/api/v1/quality-reviews/{review_id}/refuse", operation_id = "refuse_quality_review", tag = "procurement", security(("bearer" = [])),
    params(("review_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CloseReviewRequest,
    responses(
        (status = 200, body = QualityReviewDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn refuse_review(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CloseReviewRequest>,
) -> Result<Json<QualityReviewDto>, ApiError> {
    close(state, ctx, p, headers, id, req, "refuse").await
}

/// Take back a review one signed, while it waits.
#[utoipa::path(post, path = "/api/v1/quality-reviews/{review_id}/withdraw", operation_id = "withdraw_quality_review", tag = "procurement", security(("bearer" = [])),
    params(("review_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CloseReviewRequest,
    responses(
        (status = 200, body = QualityReviewDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
    ))]
pub async fn withdraw_review(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CloseReviewRequest>,
) -> Result<Json<QualityReviewDto>, ApiError> {
    close(state, ctx, p, headers, id, req, "withdraw").await
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct QueueQuery {
    /// One site; all the caller decides at when absent.
    pub branch_id: Option<Uuid>,
}

/// Posted receipt lines with stock in quarantine or on hold, oldest first, with their waiting
/// reviews. Requires `inventory.quality.release` or `inventory.quality.confirm`.
#[utoipa::path(get, path = "/api/v1/quality-queue", operation_id = "quality_queue", tag = "procurement", security(("bearer" = [])),
    params(QueueQuery),
    responses(
        (status = 200, body = QualityQueue),
        (status = 403, body = ErrorBody),
    ))]
pub async fn queue(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<QueueQuery>,
) -> Result<Json<QualityQueue>, ApiError> {
    let lines: Vec<QueueLine> =
        receiving_qa::queue(&state.directory, &p, q.branch_id.map(BranchId::from_uuid))
            .await
            .map_err(|e| ctx.err(e))?;
    let (mut users, mut skus, mut locations) = (Vec::new(), Vec::new(), Vec::new());
    for l in &lines {
        users.push(l.created_by);
        users.extend(l.posted_by);
        skus.push(l.sku_id);
        locations.push(l.location_id);
        for v in &l.pending {
            review_ids(v, &mut users, &mut skus);
        }
    }
    let names = names_for(&state, &ctx, &p, users, skus, locations).await?;
    Ok(Json(QualityQueue {
        items: lines
            .into_iter()
            .map(|l| QueueLineDto::named(l, &names))
            .collect(),
    }))
}

/// Report damage or a temperature problem on a receipt (plan 11.6). Requires
/// `procurement.receive.post` or `inventory.quality.release` at the site.
#[utoipa::path(post, path = "/api/v1/goods-receipts/{receipt_id}/exceptions", operation_id = "report_receiving_exception", tag = "procurement", security(("bearer" = [])),
    params(("receipt_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReportExceptionRequest,
    responses(
        (status = 201, body = ReceivingExceptionDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn report_exception(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ReportExceptionRequest>,
) -> Result<(StatusCode, Json<ReceivingExceptionDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.receiving_exception.create",
        &id.to_string(),
        &req,
    )?;
    let x = receiving_qa::report_exception(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        GoodsReceiptId::from_uuid(id),
        &ExceptionInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(exception_dto(&state, &ctx, &p, x).await?),
    ))
}

#[derive(Debug, Serialize, Deserialize, IntoParams, ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ExceptionQuery {
    pub receipt_id: Option<Uuid>,
    /// `true`: open only; `false`: resolved only.
    pub open: Option<bool>,
}

/// Receiving exceptions, newest first, at the sites the caller reaches. Requires
/// `procurement.po.read`, `procurement.receive.post` or `inventory.quality.release`.
#[utoipa::path(get, path = "/api/v1/receiving-exceptions", operation_id = "list_receiving_exceptions", tag = "procurement", security(("bearer" = [])),
    params(ExceptionQuery),
    responses(
        (status = 200, body = ReceivingExceptionList),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_exceptions(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ExceptionQuery>,
) -> Result<Json<ReceivingExceptionList>, ApiError> {
    let found = receiving_qa::exceptions(
        &state.directory,
        &p,
        q.receipt_id.map(GoodsReceiptId::from_uuid),
        q.open,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let (mut users, mut skus, mut locations) = (Vec::new(), Vec::new(), Vec::new());
    for x in &found {
        exception_ids(x, &mut users, &mut skus, &mut locations);
    }
    let names = names_for(&state, &ctx, &p, users, skus, locations).await?;
    Ok(Json(ReceivingExceptionList {
        items: found
            .into_iter()
            .map(|x| ReceivingExceptionDto::named(x, &names))
            .collect(),
    }))
}

/// Resolve an exception: buying (`procurement.po.draft`) for any; QA
/// (`inventory.quality.release`) for damage and temperature. A short-dated lot is accepted or
/// returned to the supplier; until accepted it cannot be released.
#[utoipa::path(post, path = "/api/v1/receiving-exceptions/{exception_id}/resolve", operation_id = "resolve_receiving_exception", tag = "procurement", security(("bearer" = [])),
    params(("exception_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ResolveExceptionRequest,
    responses(
        (status = 200, body = ReceivingExceptionDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn resolve_exception(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ResolveExceptionRequest>,
) -> Result<Json<ReceivingExceptionDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.receiving_exception.resolve",
        &id.to_string(),
        &req,
    )?;
    let x = receiving_qa::resolve_exception(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        ReceivingExceptionId::from_uuid(id),
        req.version,
        &req.resolution,
        req.note.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(exception_dto(&state, &ctx, &p, x).await?))
}
