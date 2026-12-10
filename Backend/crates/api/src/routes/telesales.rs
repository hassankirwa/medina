//! Telesales routes (plan `sales-orders`, phase 4; rule 10): call records and callbacks entered
//! by hand (no telephony, PRD FR-06), and the agent's call desk. Everything needs
//! `sales.callback.manage` at the call's or callback's site and `customers.read`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::names::Names;
use medina_application::ports::telesales::{Call, CallFilter, Callback, CallbackFilter};
use medina_application::telesales::{
    self, CallInput, CallbackInput, ChangeInput, CompleteInput, EndInput, NextInput,
};
use medina_domain::sales::calls::CallPurpose;
use medina_domain::shared::ids::{BranchId, CallId, CallbackId, CustomerId, SalesOrderId, UserId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::telesales::{
    CallDto, CallPage, CallQuery, CallbackDto, CallbackList, CallbackQuery, CallbackRequest,
    CallbackStateDto, CallbackVersionRequest, CancelCallbackRequest, ChangeCallbackRequest,
    CompleteCallbackRequest, DeskDto, DeskQuery, EndCallRequest, StartCallRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

async fn names_for(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    calls: &[&Call],
    callbacks: &[&Callback],
) -> Result<Names, ApiError> {
    let users = calls
        .iter()
        .map(|c| c.agent_id)
        .chain(callbacks.iter().flat_map(|c| {
            [Some(c.assignee_id), Some(c.created_by), c.closed_by]
                .into_iter()
                .flatten()
        }));
    names::for_users(&state.directory, p, users.collect::<Vec<_>>())
        .await
        .map_err(|e| ctx.err(e))
}

async fn call_dto(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    c: Call,
) -> Result<CallDto, ApiError> {
    let names = names_for(state, ctx, p, &[&c], &[]).await?;
    Ok(CallDto::named(c, &names))
}

async fn callback_dto(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    c: Callback,
) -> Result<CallbackDto, ApiError> {
    let names = names_for(state, ctx, p, &[], &[&c]).await?;
    Ok(CallbackDto::named(c, &names))
}

/// Calls at the sites where the caller works calls, and every collection call for a
/// `finance.collections` holder, newest first (a customer's Calls tab with
/// `customer_id`; the caller's own with `mine=true`).
#[utoipa::path(get, path = "/api/v1/calls", operation_id = "list_calls", tag = "telesales", security(("bearer" = [])),
    params(CallQuery),
    responses(
        (status = 200, body = CallPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The site or customer is not one the caller reads"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list_calls(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<CallQuery>,
) -> Result<Json<CallPage>, ApiError> {
    let filter = CallFilter {
        customer: q.customer_id.map(CustomerId::from_uuid),
        site: q.site_id.map(BranchId::from_uuid),
        purpose: q.purpose.map(Into::into),
        before: q.before,
        limit: q.limit.unwrap_or(50),
        ..CallFilter::default()
    };
    let page = telesales::list_calls(&state.directory, &p, filter, q.mine.unwrap_or(false))
        .await
        .map_err(|e| ctx.err(e))?;
    let names = names_for(
        &state,
        &ctx,
        &p,
        &page.items.iter().collect::<Vec<_>>(),
        &[],
    )
    .await?;
    Ok(Json(CallPage {
        items: page
            .items
            .into_iter()
            .map(|c| CallDto::named(c, &names))
            .collect(),
        next_before: page.next_before,
    }))
}

/// Starts a call record (CALL-00001). Requires `sales.callback.manage` at the site (a
/// collection call: `finance.collections`, at the customer's home branch) and an
/// `Idempotency-Key`. An agent is on one call at a time (`CALL_IN_PROGRESS`). A caller who is
/// not yet a customer is created as one first.
#[utoipa::path(post, path = "/api/v1/calls", operation_id = "start_call", tag = "telesales", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = StartCallRequest,
    responses(
        (status = 201, body = CallDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED or CALL_IN_PROGRESS"),
    ))]
pub async fn start_call(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<StartCallRequest>,
) -> Result<(StatusCode, Json<CallDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "calls.start", "", &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let input = CallInput {
        site: BranchId::from_uuid(req.site_id),
        customer: CustomerId::from_uuid(req.customer_id),
        purpose: req.purpose.map_or(CallPurpose::Sales, Into::into),
        direction: req.direction.into(),
        phone: req.phone,
        started_at: req.started_at,
        callback: req.callback_id.map(CallbackId::from_uuid),
    };
    let c = telesales::start_call(&state.directory, &p, &meta, &input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(call_dto(&state, &ctx, &p, c).await?),
    ))
}

#[utoipa::path(get, path = "/api/v1/calls/{call_id}", operation_id = "get_call", tag = "telesales", security(("bearer" = [])),
    params(("call_id" = Uuid, Path)),
    responses(
        (status = 200, body = CallDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_call(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CallDto>, ApiError> {
    let c = telesales::get_call(&state.directory, &p, CallId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(call_dto(&state, &ctx, &p, c).await?))
}

/// Ends the caller's own call with an outcome, notes and the order taken in it (same
/// customer; required with `order_taken`). Requires an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/calls/{call_id}/end", operation_id = "end_call", tag = "telesales", security(("bearer" = [])),
    params(("call_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = EndCallRequest,
    responses(
        (status = 200, body = CallDto),
        (status = 403, body = ErrorBody, description = "Not the caller's own call"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (already ended) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn end_call(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<EndCallRequest>,
) -> Result<Json<CallDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "calls.end", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let input = EndInput {
        expected_version: req.expected_version,
        outcome: req.outcome.into(),
        notes: req.notes,
        order: req.order_id.map(SalesOrderId::from_uuid),
        duration_seconds: req.duration_seconds,
    };
    let c = telesales::end_call(&state.directory, &p, &meta, CallId::from_uuid(id), &input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(call_dto(&state, &ctx, &p, c).await?))
}

/// Callbacks at the sites where the caller works calls: open ones earliest due first, then
/// closed ones newest first.
#[utoipa::path(get, path = "/api/v1/callbacks", operation_id = "list_callbacks", tag = "telesales", security(("bearer" = [])),
    params(CallbackQuery),
    responses(
        (status = 200, body = CallbackList),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list_callbacks(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<CallbackQuery>,
) -> Result<Json<CallbackList>, ApiError> {
    let filter = CallbackFilter {
        customer: q.customer_id.map(CustomerId::from_uuid),
        site: q.site_id.map(BranchId::from_uuid),
        purpose: q.purpose.map(Into::into),
        open: q.state.map(|s| matches!(s, CallbackStateDto::Open)),
        limit: q.limit.unwrap_or(100),
        ..CallbackFilter::default()
    };
    let items = telesales::list_callbacks(&state.directory, &p, filter, q.mine.unwrap_or(false))
        .await
        .map_err(|e| ctx.err(e))?;
    let names = names_for(&state, &ctx, &p, &[], &items.iter().collect::<Vec<_>>()).await?;
    Ok(Json(CallbackList {
        items: items
            .into_iter()
            .map(|c| CallbackDto::named(c, &names))
            .collect(),
    }))
}

/// Schedules a callback. Requires `sales.callback.manage` at the site and an
/// `Idempotency-Key`; the assignee (default the caller) must take callbacks there.
#[utoipa::path(post, path = "/api/v1/callbacks", operation_id = "create_callback", tag = "telesales", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CallbackRequest,
    responses(
        (status = 201, body = CallbackDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn create_callback(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CallbackRequest>,
) -> Result<(StatusCode, Json<CallbackDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "callbacks.create", "", &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let input = CallbackInput {
        site: BranchId::from_uuid(req.site_id),
        customer: CustomerId::from_uuid(req.customer_id),
        purpose: req.purpose.map_or(CallPurpose::Sales, Into::into),
        assignee: req.assignee_id.map(UserId::from_uuid),
        due_at: req.due_at,
        reason: req.reason,
        source_call: req.call_id.map(CallId::from_uuid),
    };
    let c = telesales::create_callback(&state.directory, &p, &meta, &input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(callback_dto(&state, &ctx, &p, c).await?),
    ))
}

#[utoipa::path(get, path = "/api/v1/callbacks/{callback_id}", operation_id = "get_callback", tag = "telesales", security(("bearer" = [])),
    params(("callback_id" = Uuid, Path)),
    responses(
        (status = 200, body = CallbackDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_callback(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CallbackDto>, ApiError> {
    let c = telesales::get_callback(&state.directory, &p, CallbackId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(callback_dto(&state, &ctx, &p, c).await?))
}

/// Reschedules or reassigns an open callback at its version. Requires an `Idempotency-Key`.
#[utoipa::path(put, path = "/api/v1/callbacks/{callback_id}", operation_id = "change_callback", tag = "telesales", security(("bearer" = [])),
    params(("callback_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ChangeCallbackRequest,
    responses(
        (status = 200, body = CallbackDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (closed) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn change_callback(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ChangeCallbackRequest>,
) -> Result<Json<CallbackDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "callbacks.change", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let input = ChangeInput {
        expected_version: req.expected_version,
        assignee: req.assignee_id.map(UserId::from_uuid),
        due_at: req.due_at,
        reason: req.reason,
    };
    let c = telesales::change_callback(
        &state.directory,
        &p,
        &meta,
        CallbackId::from_uuid(id),
        &input,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(callback_dto(&state, &ctx, &p, c).await?))
}

/// Marks an open callback as being worked on. Requires an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/callbacks/{callback_id}/start", operation_id = "start_callback", tag = "telesales", security(("bearer" = [])),
    params(("callback_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CallbackVersionRequest,
    responses(
        (status = 200, body = CallbackDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn start_callback(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CallbackVersionRequest>,
) -> Result<Json<CallbackDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "callbacks.start", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let c = telesales::start_callback(
        &state.directory,
        &p,
        &meta,
        CallbackId::from_uuid(id),
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(callback_dto(&state, &ctx, &p, c).await?))
}

/// Completes a callback with its outcome, the call that completed it and, if wanted, the next
/// callback (scheduled in the same step). Requires an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/callbacks/{callback_id}/complete", operation_id = "complete_callback", tag = "telesales", security(("bearer" = [])),
    params(("callback_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CompleteCallbackRequest,
    responses(
        (status = 200, body = CallbackDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn complete_callback(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CompleteCallbackRequest>,
) -> Result<Json<CallbackDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "callbacks.complete", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let input = CompleteInput {
        expected_version: req.expected_version,
        outcome: req.outcome,
        call: req.call_id.map(CallId::from_uuid),
        next: req.next.map(|n| NextInput {
            assignee: n.assignee_id.map(UserId::from_uuid),
            due_at: n.due_at,
            reason: n.reason,
        }),
    };
    let c = telesales::complete_callback(
        &state.directory,
        &p,
        &meta,
        CallbackId::from_uuid(id),
        &input,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(callback_dto(&state, &ctx, &p, c).await?))
}

/// Cancels an open callback with a reason. Requires an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/callbacks/{callback_id}/cancel", operation_id = "cancel_callback", tag = "telesales", security(("bearer" = [])),
    params(("callback_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CancelCallbackRequest,
    responses(
        (status = 200, body = CallbackDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn cancel_callback(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CancelCallbackRequest>,
) -> Result<Json<CallbackDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "callbacks.cancel", &id.to_string(), &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let c = telesales::cancel_callback(
        &state.directory,
        &p,
        &meta,
        CallbackId::from_uuid(id),
        req.expected_version,
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(callback_dto(&state, &ctx, &p, c).await?))
}

/// The caller's call desk (T1): their open callbacks by when they are due (overdue, due now,
/// later today at the site, upcoming), their call in progress and their last 10 calls.
#[utoipa::path(get, path = "/api/v1/telesales/desk", operation_id = "get_call_desk", tag = "telesales", security(("bearer" = [])),
    params(DeskQuery),
    responses(
        (status = 200, body = DeskDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn desk(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<DeskQuery>,
) -> Result<Json<DeskDto>, ApiError> {
    let d = telesales::desk(&state.directory, &p, q.site_id.map(BranchId::from_uuid))
        .await
        .map_err(|e| ctx.err(e))?;
    let callbacks: Vec<&Callback> = d
        .overdue
        .iter()
        .chain(&d.due_now)
        .chain(&d.later_today)
        .chain(&d.upcoming)
        .collect();
    let calls: Vec<&Call> = d.recent_calls.iter().chain(d.open_call.as_ref()).collect();
    let names = names_for(&state, &ctx, &p, &calls, &callbacks).await?;
    Ok(Json(DeskDto::named(d, &names)))
}
