//! Pricing routes (phase 2): the governed pricing setting (ADR 0007, BD-04) and SKU costs
//! (BD-07).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::settings::SettingProposal;
use medina_application::{costing, settings};
use medina_domain::settings::{PricingInput, ProposalAction, SettingKey};
use medina_domain::shared::ids::{CostChangeId, SettingProposalId, SkuId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::pricing::{
    CostChangeDto, CostChangePage, PricingProposalDto, PricingProposalPage, PricingProposalPatch,
    PricingProposalRequest, PricingSettingsDto, ProposalStepPath, ProposalStepRequest, SkuCostDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// Proposals as returned, with the names of the people on them.
async fn named(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    proposals: Vec<SettingProposal>,
) -> Result<Vec<PricingProposalDto>, ApiError> {
    let refs: Vec<&SettingProposal> = proposals.iter().collect();
    let names = names::for_proposals(&state.directory, p, &refs)
        .await
        .map_err(|e| ctx.err(e))?;
    proposals
        .into_iter()
        .map(|proposal| {
            let value = settings::pricing_of(&proposal.value).map_err(|e| ctx.err(e))?;
            Ok(PricingProposalDto::named(proposal, value, &names))
        })
        .collect()
}

async fn one(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    proposal: SettingProposal,
) -> Result<PricingProposalDto, ApiError> {
    named(state, ctx, p, vec![proposal])
        .await?
        .pop()
        .ok_or_else(|| ctx.err(medina_application::AppError::internal("no proposal")))
}

/// The pricing setting in force (`null` until one is approved) and the proposal under way.
/// Requires `pricing.manage` or `pricing.approve`.
#[utoipa::path(get, path = "/api/v1/settings/pricing", operation_id = "get_pricing_settings", tag = "pricing", security(("bearer" = [])),
    responses(
        (status = 200, body = PricingSettingsDto),
        (status = 403, body = ErrorBody),
    ))]
pub async fn get_settings(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<PricingSettingsDto>, ApiError> {
    let view = settings::get_setting(&state.directory, &p, SettingKey::Pricing)
        .await
        .map_err(|e| ctx.err(e))?;
    let effective = match view.effective {
        Some(e) => Some(one(&state, &ctx, &p, e).await?),
        None => None,
    };
    Ok(Json(PricingSettingsDto {
        effective,
        pending: named(&state, &ctx, &p, view.pending).await?,
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HistoryQuery {
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_before` from the previous page.
    pub before: Option<Uuid>,
}

/// Every pricing proposal, newest first: approved versions with when they took effect,
/// rejected and withdrawn ones with why. Requires `pricing.manage` or `pricing.approve`.
#[utoipa::path(get, path = "/api/v1/settings/pricing/history", operation_id = "list_pricing_setting_history", tag = "pricing", security(("bearer" = [])),
    params(HistoryQuery),
    responses(
        (status = 200, body = PricingProposalPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<PricingProposalPage>, ApiError> {
    let page = settings::history(
        &state.directory,
        &p,
        SettingKey::Pricing,
        q.before.map(SettingProposalId::from_uuid),
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(PricingProposalPage {
        items: named(&state, &ctx, &p, page.items).await?,
        next_before: page.next_before.map(|b| b.as_uuid()),
    }))
}

/// Drafts a change to the pricing setting, with a comment. Requires `pricing.manage` and an
/// `Idempotency-Key`. One change is under way at a time.
#[utoipa::path(post, path = "/api/v1/settings/pricing/proposals", operation_id = "propose_pricing_settings", tag = "pricing", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = PricingProposalRequest,
    responses(
        (status = 201, body = PricingProposalDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PROPOSAL_PENDING (a draft or submitted proposal exists) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each value field, or a missing comment"),
    ))]
pub async fn propose(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<PricingProposalRequest>,
) -> Result<(StatusCode, Json<PricingProposalDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "settings.pricing.propose", "", &req)?;
    let proposal = settings::propose_pricing(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &PricingInput::from(&req.value),
        Some(&req.comment),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(one(&state, &ctx, &p, proposal).await?),
    ))
}

/// One pricing proposal. Requires `pricing.manage` or `pricing.approve`.
#[utoipa::path(get, path = "/api/v1/settings/pricing/proposals/{proposal_id}", operation_id = "get_pricing_proposal", tag = "pricing", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    responses(
        (status = 200, body = PricingProposalDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PricingProposalDto>, ApiError> {
    let proposal = settings::get_proposal(
        &state.directory,
        &p,
        SettingKey::Pricing,
        SettingProposalId::from_uuid(id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(one(&state, &ctx, &p, proposal).await?))
}

/// Edits a draft. Requires `pricing.manage` and `expected_version`; the editor can no longer
/// approve or reject it.
#[utoipa::path(patch, path = "/api/v1/settings/pricing/proposals/{proposal_id}", operation_id = "update_pricing_proposal", tag = "pricing", security(("bearer" = [])),
    params(("proposal_id" = Uuid, Path)),
    request_body = PricingProposalPatch,
    responses(
        (status = 200, body = PricingProposalDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE (no longer a draft)"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_proposal(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PricingProposalPatch>,
) -> Result<Json<PricingProposalDto>, ApiError> {
    let value = req.value.as_ref().map(PricingInput::from);
    let proposal = settings::update_pricing_proposal(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SettingProposalId::from_uuid(id),
        req.expected_version,
        value.as_ref(),
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(one(&state, &ctx, &p, proposal).await?))
}

/// Submits, approves, rejects or withdraws a pricing proposal, under a lock on it. Submit and
/// withdraw need `pricing.manage`; approve and reject `pricing.approve`, never by whoever
/// drafted, edited or submitted it. A reject needs a `comment`. Requires an
/// `Idempotency-Key`. An approved proposal is in force at once.
#[utoipa::path(post, path = "/api/v1/settings/pricing/proposals/{proposal_id}/{step}", operation_id = "step_pricing_proposal", tag = "pricing", security(("bearer" = [])),
    params(
        ("proposal_id" = Uuid, Path),
        ("step" = ProposalStepPath, Path),
        ("Idempotency-Key" = String, Header),
    ),
    request_body = ProposalStepRequest,
    responses(
        (status = 200, body = PricingProposalDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, or SELF_APPROVAL: the approver drafted, edited or submitted it"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "A reject without a comment"),
    ))]
pub async fn step(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, ProposalStepPath)>,
    ApiJson(req): ApiJson<ProposalStepRequest>,
) -> Result<Json<PricingProposalDto>, ApiError> {
    let action = ProposalAction::from(step);
    let operation = format!("settings.pricing.{action}");
    let key = idempotency_key(&headers, &ctx, &operation, &id.to_string(), &req)?;
    let proposal = settings::step_proposal(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        SettingKey::Pricing,
        SettingProposalId::from_uuid(id),
        action,
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(one(&state, &ctx, &p, proposal).await?))
}

/// A SKU's moving weighted-average landed cost in the organization's one pool, its last
/// receipt cost and the stock it covers (BD-07). Requires `pricing.manage` or
/// `pricing.approve`.
#[utoipa::path(get, path = "/api/v1/skus/{sku_id}/cost", operation_id = "get_sku_cost", tag = "pricing", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path)),
    responses(
        (status = 200, body = SkuCostDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn sku_cost(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(sku_id): ApiPath<Uuid>,
) -> Result<Json<SkuCostDto>, ApiError> {
    let cost = costing::sku_cost(&state.directory, &p, SkuId::from_uuid(sku_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(cost.into()))
}

/// Every move of a SKU's average, newest first: each goods receipt and each reversal, with
/// the stock it was averaged over. Requires `pricing.manage` or `pricing.approve`.
#[utoipa::path(get, path = "/api/v1/skus/{sku_id}/cost/history", operation_id = "list_sku_cost_history", tag = "pricing", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path), HistoryQuery),
    responses(
        (status = 200, body = CostChangePage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn sku_cost_history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(sku_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<CostChangePage>, ApiError> {
    let page = costing::cost_changes(
        &state.directory,
        &p,
        SkuId::from_uuid(sku_id),
        q.before.map(CostChangeId::from_uuid),
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names::for_cost_changes(&state.directory, &p, &page.items)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(CostChangePage {
        items: page
            .items
            .into_iter()
            .map(|c| CostChangeDto::named(c, &names))
            .collect(),
        next_before: page.next_before.map(|b| b.as_uuid()),
    }))
}
