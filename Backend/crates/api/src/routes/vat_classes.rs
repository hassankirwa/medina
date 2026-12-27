//! Product VAT classes (plan `finance-revision` 10B, F4; ADR 0021).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::vat_classes::{self, VatClassInput};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::vat_classes::{
    DecideVatClassRequest, ProposeVatClassesRequest, UnclassifiedProductDto, VatClassDto,
    VatClassSalesDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct VatClassQuery {
    /// `proposed`, `approved`, `rejected` or `withdrawn`.
    pub status: Option<String>,
    pub product_id: Option<Uuid>,
    /// 1-1000, default 200.
    pub limit: Option<i64>,
}

/// Products' VAT classes, newest first. Requires `finance.read`, `.manage` or `.approve`.
#[utoipa::path(get, path = "/api/v1/finance/vat-classes", operation_id = "list_vat_classes", tag = "finance", security(("bearer" = [])),
    params(VatClassQuery),
    responses((status = 200, body = Vec<VatClassDto>), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<VatClassQuery>,
) -> Result<Json<Vec<VatClassDto>>, ApiError> {
    let found = vat_classes::list(
        &state.directory,
        &p,
        q.status.as_deref(),
        q.product_id,
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

/// Proposes one product's class or many, all or none. Requires `finance.manage`; a second
/// person approves each.
#[utoipa::path(post, path = "/api/v1/finance/vat-classes", operation_id = "propose_vat_classes", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = ProposeVatClassesRequest,
    responses(
        (status = 201, body = Vec<VatClassDto>),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "an unknown product"),
        (status = 409, body = ErrorBody, description = "VAT_CLASS_PENDING"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn propose(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<ProposeVatClassesRequest>,
) -> Result<(StatusCode, Json<Vec<VatClassDto>>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.vat_class.propose", "", &req)?;
    let input: Vec<VatClassInput> = req.proposals.iter().map(Into::into).collect();
    let saved = vat_classes::propose(&state.directory, &p, ctx.request_id.clone(), key, &input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(saved.into_iter().map(Into::into).collect()),
    ))
}

/// Approves or rejects a proposal (`finance.approve`, not its proposer), or withdraws it (its
/// proposer).
#[utoipa::path(post, path = "/api/v1/finance/vat-classes/{id}/decision", operation_id = "decide_vat_class", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = DecideVatClassRequest,
    responses(
        (status = 200, body = VatClassDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, VAT_CLASS_DECIDED, VAT_CLASS_SAME_DAY or SELF_APPROVAL"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn decide(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<DecideVatClassRequest>,
) -> Result<Json<VatClassDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.vat_class.decide",
        &id.to_string(),
        &req,
    )?;
    let after = vat_classes::decide(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        req.action.trim(),
        req.note.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(after.into()))
}

/// Approved products with no approved VAT class today. Same permissions as the list.
#[utoipa::path(get, path = "/api/v1/finance/vat-classes/unclassified", operation_id = "list_unclassified_products", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = Vec<UnclassifiedProductDto>), (status = 403, body = ErrorBody)))]
pub async fn unclassified(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<UnclassifiedProductDto>>, ApiError> {
    let found = vat_classes::unclassified(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MonthQuery {
    /// `YYYY-MM`.
    pub month: String,
}

/// A month's issued sales by VAT treatment (standard, zero-rated, exempt) for the VAT return.
/// Same permissions as the list.
#[utoipa::path(get, path = "/api/v1/finance/reports/sales-by-vat-class", operation_id = "sales_by_vat_class", tag = "finance", security(("bearer" = [])),
    params(MonthQuery),
    responses((status = 200, body = VatClassSalesDto), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn sales_by_class(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<MonthQuery>,
) -> Result<Json<VatClassSalesDto>, ApiError> {
    let (from, to, rows) = vat_classes::sales_by_class(&state.directory, &p, &q.month)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(VatClassSalesDto::of(from, to, rows)))
}
