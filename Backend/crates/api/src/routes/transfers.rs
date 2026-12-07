//! Stock transfer routes (ADR 0014; plan `branch-pricing` phase 3): the main warehouse sends
//! stock to a branch. A branch requests, the main warehouse approves (never the requester)
//! and dispatches, the branch receives and counts what is short or damaged; a short quantity
//! is later settled as found or lost.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::transfers::{
    DispatchInput, NewTransferLine, ReceiveInput, ResolveInput, TransferFilter,
};
use medina_application::transfers::{self, TransferView};
use medina_domain::shared::ids::{BranchId, TransferId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::transfers::{
    DispatchRequest, ReceiveRequest, ResolveRequest, TransferDto, TransferPage, TransferPatch,
    TransferRequest, TransferStatusDto, TransferStepRequest, TransferSummaryDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

async fn named(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    view: TransferView,
) -> Result<TransferDto, ApiError> {
    let names = names::for_transfers(&state.directory, p, &[&view.transfer])
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(TransferDto::named(view, &names))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TransferQuery {
    pub status: Option<TransferStatusDto>,
    /// Sent from or to this site.
    pub branch_id: Option<Uuid>,
    /// `true`: only transfers with a short quantity not yet settled.
    pub open_short: Option<bool>,
    /// `next_before` from the previous page.
    pub before: Option<i32>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
}

/// Transfers to or from the sites the caller reads, newest first. Requires a transfer
/// permission or `inventory.stock.read` at a site.
#[utoipa::path(get, path = "/api/v1/transfers", operation_id = "list_transfers", tag = "transfers", security(("bearer" = [])),
    params(TransferQuery),
    responses(
        (status = 200, body = TransferPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The branch is not one the caller reads"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<TransferQuery>,
) -> Result<Json<TransferPage>, ApiError> {
    let filter = TransferFilter {
        status: q.status.map(Into::into),
        branch: q.branch_id.map(BranchId::from_uuid),
        open_short: q.open_short.unwrap_or(false),
        visible: None,
        before: q.before,
        limit: q.limit.unwrap_or(50),
    };
    let page = transfers::list(&state.directory, &p, filter)
        .await
        .map_err(|e| ctx.err(e))?;
    let names = names::for_transfer_list(&state.directory, &p, &page.items)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(TransferPage {
        items: page
            .items
            .into_iter()
            .map(|t| TransferSummaryDto::named(t, &page.branches, &names))
            .collect(),
        next_before: page.next_before,
    }))
}

/// Drafts a transfer from the main warehouse to a branch. Requires `transfers.request` at
/// the receiving branch and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/transfers", operation_id = "create_transfer", tag = "transfers", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = TransferRequest,
    responses(
        (status = 201, body = TransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "A branch is not found"),
        (status = 409, body = ErrorBody, description = "IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: the sites (main warehouse to an active branch), a line's SKU, unit or quantity, the note"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<TransferRequest>,
) -> Result<(StatusCode, Json<TransferDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "transfers.create", "", &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = transfers::create(
        &state.directory,
        &p,
        &meta,
        req.from_branch_id.map(BranchId::from_uuid),
        BranchId::from_uuid(req.to_branch_id),
        req.note.as_deref(),
        req.lines.iter().map(NewTransferLine::from).collect(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(named(&state, &ctx, &p, view).await?),
    ))
}

/// One transfer with its lines, batches and resolutions. Readers at either site.
#[utoipa::path(get, path = "/api/v1/transfers/{transfer_id}", operation_id = "get_transfer", tag = "transfers", security(("bearer" = [])),
    params(("transfer_id" = Uuid, Path)),
    responses(
        (status = 200, body = TransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<TransferDto>, ApiError> {
    let view = transfers::get(&state.directory, &p, TransferId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Edits a draft's note or lines. Requires `transfers.request` at the receiving branch and
/// an `Idempotency-Key`.
#[utoipa::path(patch, path = "/api/v1/transfers/{transfer_id}", operation_id = "update_transfer", tag = "transfers", security(("bearer" = [])),
    params(("transfer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = TransferPatch,
    responses(
        (status = 200, body = TransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (no longer a draft) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<TransferPatch>,
) -> Result<Json<TransferDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "transfers.update", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = transfers::update(
        &state.directory,
        &p,
        &meta,
        TransferId::from_uuid(id),
        req.expected_version,
        req.note.as_ref().map(Option::as_deref),
        req.lines
            .as_ref()
            .map(|lines| lines.iter().map(NewTransferLine::from).collect()),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Submits, approves, rejects or cancels. Submitting and cancelling before approval need
/// `transfers.request` at the receiving branch; approving, rejecting and cancelling an
/// approved transfer need `transfers.approve` at the supplying site, and whoever drafted,
/// edited or submitted it may not decide it. Rejecting and cancelling need a comment.
#[utoipa::path(post, path = "/api/v1/transfers/{transfer_id}/steps", operation_id = "step_transfer", tag = "transfers", security(("bearer" = [])),
    params(("transfer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = TransferStepRequest,
    responses(
        (status = 200, body = TransferDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: comment"),
    ))]
pub async fn step(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<TransferStepRequest>,
) -> Result<Json<TransferDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "transfers.step", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = transfers::step(
        &state.directory,
        &p,
        &meta,
        TransferId::from_uuid(id),
        req.step.into(),
        req.expected_version,
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Dispatches an approved transfer from the batches picked: one ledger posting moves them
/// into the supplying site's transit location, and each line's transfer price is fixed at
/// the organization average cost plus the transfer markup. Requires `transfers.dispatch` at
/// the supplying site, an approved pricing setting and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/transfers/{transfer_id}/dispatch", operation_id = "dispatch_transfer", tag = "transfers", security(("bearer" = [])),
    params(("transfer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = DispatchRequest,
    responses(
        (status = 200, body = TransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not approved), INSUFFICIENT_STOCK, NO_COST (a SKU has no average cost yet), PRICING_SETTINGS_NOT_APPROVED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each pick: line, batch (of the line's SKU, not expired), location (a store location of the supplying site), quantity (a line's picks total at most its quantity)"),
    ))]
pub async fn dispatch(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<DispatchRequest>,
) -> Result<Json<TransferDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "transfers.dispatch", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = transfers::dispatch(
        &state.directory,
        &p,
        &meta,
        TransferId::from_uuid(id),
        &DispatchInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Receives a dispatched transfer: what arrived of each batch, good or damaged. The supplying
/// site's transit releases it and the branch receives it (available or damaged) in one
/// transaction, and the branch's own average cost of each SKU moves. What is neither
/// received nor damaged stays short until resolved. Requires `transfers.receive` at the
/// branch and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/transfers/{transfer_id}/receive", operation_id = "receive_transfer", tag = "transfers", security(("bearer" = [])),
    params(("transfer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReceiveRequest,
    responses(
        (status = 200, body = TransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not dispatched), NO_RECEIVING_LOCATION, PRICING_SETTINGS_NOT_APPROVED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: location_id, or a pick (every dispatched batch once; received plus damaged at most what was sent; an expired batch is recorded as damaged)"),
    ))]
pub async fn receive(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ReceiveRequest>,
) -> Result<Json<TransferDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "transfers.receive", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = transfers::receive(
        &state.directory,
        &p,
        &meta,
        TransferId::from_uuid(id),
        &ReceiveInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}

/// Settles part of a batch's short quantity: found (received now, at the transfer's
/// receiving location, moving the branch cost) or lost (written off from transit at the
/// supplying site). Requires `transfers.approve` at the supplying site, a reason and an
/// `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/transfers/{transfer_id}/resolutions", operation_id = "resolve_transfer", tag = "transfers", security(("bearer" = [])),
    params(("transfer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ResolveRequest,
    responses(
        (status = 200, body = TransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not received), BATCH_EXPIRED (found stock that has expired is written off instead) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: line_no, pick_no, quantity (at most what is open), reason"),
    ))]
pub async fn resolve(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ResolveRequest>,
) -> Result<Json<TransferDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "transfers.resolve", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let view = transfers::resolve(
        &state.directory,
        &p,
        &meta,
        TransferId::from_uuid(id),
        &ResolveInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, view).await?))
}
