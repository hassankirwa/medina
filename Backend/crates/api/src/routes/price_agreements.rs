//! Customer price agreements (plan `sales-customers` phase 3; BD-47, BD-52) and what a
//! customer pays. An agreement's prices move only through price change requests on it:
//! submit, approve (a second person), reject and withdraw them at `/price-changes/{id}/...`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::names;
use medina_application::price_agreements::{
    self, AgreementInput, AgreementLineInput, AgreementQuery, AmendmentInput,
};
use medina_domain::shared::ids::{BranchId, CustomerId, PriceListId, SkuId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::price_agreements::{
    AgreementLineRequest, AgreementStatusDto, CustomerPricesDto, PriceAgreementAmendment,
    PriceAgreementDto, PriceAgreementList, PriceAgreementRequest,
};
use crate::dto::prices::PriceChangeDto;
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::routes::prices::change_dto;

fn lines(req: &[AgreementLineRequest]) -> Vec<AgreementLineInput> {
    req.iter()
        .map(|l| AgreementLineInput {
            sku: SkuId::from_uuid(l.sku_id),
            unit_code: l.unit_code.clone(),
            price: l.price.clone(),
        })
        .collect()
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PriceAgreementQuery {
    pub status: Option<AgreementStatusDto>,
    /// The selling site.
    pub branch_id: Option<Uuid>,
    pub customer_id: Option<Uuid>,
    /// Active or scheduled agreements whose period ends within this many days (0-366).
    pub ending_within_days: Option<i64>,
}

/// Customer price agreements, newest number first, each with its status today at its site.
/// Requires `pricing.manage`, `pricing.approve` or `pricing.quote` (a quoter sees the sites
/// they quote at).
#[utoipa::path(get, path = "/api/v1/price-agreements", operation_id = "list_price_agreements", tag = "pricing", security(("bearer" = [])),
    params(PriceAgreementQuery),
    responses(
        (status = 200, body = PriceAgreementList),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PriceAgreementQuery>,
) -> Result<Json<PriceAgreementList>, ApiError> {
    let items = price_agreements::list_agreements(
        &state.directory,
        &p,
        &AgreementQuery {
            customer: q.customer_id.map(CustomerId::from_uuid),
            branch: q.branch_id.map(BranchId::from_uuid),
            status: q.status.map(Into::into),
            ending_within_days: q.ending_within_days,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(PriceAgreementList {
        items: items.into_iter().map(Into::into).collect(),
    }))
}

/// One agreement: its prices in force (each against the site's list price at the customer's
/// level), the open request's lines and every request made on it. Minimum, margin and
/// `below_minimum` need `pricing.manage` or `pricing.approve` and are null otherwise
/// (BD-43).
#[utoipa::path(get, path = "/api/v1/price-agreements/{agreement_id}", operation_id = "get_price_agreement", tag = "pricing", security(("bearer" = [])),
    params(("agreement_id" = Uuid, Path)),
    responses(
        (status = 200, body = PriceAgreementDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PriceAgreementDto>, ApiError> {
    let view = price_agreements::get_agreement(&state.directory, &p, PriceListId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    let users = view
        .changes
        .iter()
        .flat_map(|c| [Some(c.created_by), c.decided_by])
        .flatten()
        .collect::<Vec<_>>();
    let names = names::for_users(&state.directory, &p, users)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(PriceAgreementDto::new(view, &names)))
}

/// Drafts a customer price agreement (AG-0001) at a selling site for a period, with its first
/// price change request effective from `valid_from`. Submit and approve that request (a
/// second person) to put the prices in force; a price under the site's minimum needs the
/// approver's override with a reason. Requires `pricing.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/price-agreements", operation_id = "create_price_agreement", tag = "pricing", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = PriceAgreementRequest,
    responses(
        (status = 201, body = PriceChangeDto, description = "The agreement's first request; `agreement` names it"),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "Customer or site not found"),
        (status = 409, body = ErrorBody, description = "AGREEMENT_OVERLAPS (the customer has an agreement at the site for part of the period), PRICING_SETTINGS_NOT_APPROVED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `branch_id`, `valid_from`, `valid_to`, `reason`, `lines[i].sku_id`, `lines[i].unit_code`, `lines[i].price`"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<PriceAgreementRequest>,
) -> Result<(StatusCode, Json<PriceChangeDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "pricing.price_agreement.create", "", &req)?;
    let view = price_agreements::create_agreement(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &AgreementInput {
            customer: CustomerId::from_uuid(req.customer_id),
            branch: BranchId::from_uuid(req.branch_id),
            valid_from: req.valid_from.clone(),
            valid_to: req.valid_to.clone(),
            reason: Some(req.reason.clone()),
            lines: lines(&req.lines),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(change_dto(&state, &ctx, &p, view).await?),
    ))
}

/// Drafts an amendment: new or changed prices on the agreement from `effective_from`
/// (within its period). One request open at a time; an expired agreement is not amended.
/// Requires `pricing.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/price-agreements/{agreement_id}/changes", operation_id = "amend_price_agreement", tag = "pricing", security(("bearer" = [])),
    params(("agreement_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = PriceAgreementAmendment,
    responses(
        (status = 201, body = PriceChangeDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (a request is open, or the agreement ended), AGREEMENT_CHANGE_OPEN (another request was opened at the same time), AGREEMENT_OVERLAPS (a newer agreement now covers part of the period), PRICING_SETTINGS_NOT_APPROVED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `effective_from` (outside the period), `reason`, `lines[i]...` (a price already in force)"),
    ))]
pub async fn amend(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PriceAgreementAmendment>,
) -> Result<(StatusCode, Json<PriceChangeDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "pricing.price_agreement.amend",
        &id.to_string(),
        &req,
    )?;
    let view = price_agreements::amend_agreement(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        PriceListId::from_uuid(id),
        &AmendmentInput {
            effective_from: req.effective_from.clone(),
            reason: Some(req.reason.clone()),
            lines: lines(&req.lines),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(change_dto(&state, &ctx, &p, view).await?),
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CustomerPricesQuery {
    pub sku_id: Uuid,
    /// The selling site.
    pub branch_id: Uuid,
    /// `YYYY-MM-DD`; default today at the site.
    pub date: Option<String>,
}

/// What a customer pays for a SKU at a site on a day, per sale unit, and where each price
/// comes from: their agreement there, else the site's own list at their price level, else
/// the organization list at that level. Requires `customers.read` and `pricing.quote` at the
/// site (or `pricing.manage` / `pricing.approve`).
#[utoipa::path(get, path = "/api/v1/customers/{customer_id}/prices", operation_id = "get_customer_prices", tag = "pricing", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), CustomerPricesQuery),
    responses(
        (status = 200, body = CustomerPricesDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "Customer, SKU or site not found"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `date`"),
    ))]
pub async fn customer_prices(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<CustomerPricesQuery>,
) -> Result<Json<CustomerPricesDto>, ApiError> {
    let prices = price_agreements::customer_prices(
        &state.directory,
        &p,
        CustomerId::from_uuid(id),
        SkuId::from_uuid(q.sku_id),
        BranchId::from_uuid(q.branch_id),
        q.date.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(prices.into()))
}
