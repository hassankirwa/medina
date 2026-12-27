//! Delivery run routes (plan `sales-delivery`, phase 2): plan a run of packed orders and
//! dispatched transfers, dispatch it (staging → transit, all or nothing), record each stop's
//! outcome (proof of delivery) and keep the signed note.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::AppError;
use medina_application::delivery;
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::delivery::{
    DeliveryRun, OutcomeInput, RunFilter, RunInput, StopRef,
};
use medina_domain::sales::delivery::LineReport;
use medina_domain::shared::ids::{BranchId, DeliveryRunId, SalesOrderId, TransferId};
use time::Date;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::delivery::{
    CancelRunRequest, DeliveryRunDto, DeliveryRunPage, DeliveryRunSummaryDto, DispatchRunRequest,
    OutcomeRequest, ReplaceRunRequest, RunQuery, RunRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

async fn named(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    run: &DeliveryRun,
) -> Result<DeliveryRunDto, ApiError> {
    let names = names::for_delivery_run(&state.directory, p, run)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(DeliveryRunDto::named(run, &names))
}

fn date(field: &str, raw: &str) -> Result<Date, AppError> {
    medina_application::credit::parse_date(raw)
        .ok_or_else(|| AppError::field(field, "a date YYYY-MM-DD"))
}

fn run_input(req: &RunRequest) -> Result<RunInput, AppError> {
    let stops = req
        .stops
        .iter()
        .enumerate()
        .map(|(i, s)| match (s.order_id, s.transfer_id) {
            (Some(o), None) => Ok(StopRef::Order(SalesOrderId::from_uuid(o))),
            (None, Some(t)) => Ok(StopRef::Transfer(TransferId::from_uuid(t))),
            _ => Err(AppError::field(
                format!("stops[{i}]"),
                "an order_id or a transfer_id",
            )),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RunInput {
        site: BranchId::from_uuid(req.site_id),
        route_id: req.route_id,
        run_date: date("run_date", &req.run_date)?,
        vehicle: req.vehicle.clone(),
        driver: req.driver.clone(),
        note: req.note.clone(),
        stops,
    })
}

/// Delivery runs at the sites the caller may read, latest date first.
#[utoipa::path(get, path = "/api/v1/delivery-runs", operation_id = "list_delivery_runs", tag = "warehouse", security(("bearer" = [])),
    params(RunQuery),
    responses((status = 200, body = DeliveryRunPage), (status = 422, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<RunQuery>,
) -> Result<Json<DeliveryRunPage>, ApiError> {
    let run_date = q
        .run_date
        .as_deref()
        .map(|d| date("run_date", d))
        .transpose()
        .map_err(|e| ctx.err(e))?;
    let items = delivery::list_runs(
        &state.directory,
        &p,
        &RunFilter {
            sites: None,
            site: q.site_id.map(BranchId::from_uuid),
            status: q.status.map(Into::into),
            run_date,
            limit: q.limit.unwrap_or(50),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(DeliveryRunPage {
        items: items.iter().map(DeliveryRunSummaryDto::from).collect(),
    }))
}

/// Plans a run (DR number) at one site: a route, date, vehicle and driver (free text) and
/// ordered stops, each a packed delivery order or a transfer already dispatched from the site
/// (G5, G6), none on another planned or open run. Needs `inventory.dispatch.post` at the site.
#[utoipa::path(post, path = "/api/v1/delivery-runs", operation_id = "create_delivery_run", tag = "warehouse", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = RunRequest,
    responses(
        (status = 201, body = DeliveryRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (an order not packed, a transfer not dispatched, a stop on another run) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: stops, run_date, route_id, vehicle, driver, note"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<RunRequest>,
) -> Result<(StatusCode, Json<DeliveryRunDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "delivery_runs.create", "", &req)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let input = run_input(&req).map_err(|e| ctx.err(e))?;
    let run = delivery::create_run(&state.directory, &p, &meta, &input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(named(&state, &ctx, &p, &run).await?),
    ))
}

/// One run with its stops and their outcomes.
#[utoipa::path(get, path = "/api/v1/delivery-runs/{run_id}", operation_id = "get_delivery_run", tag = "warehouse", security(("bearer" = [])),
    params(("run_id" = Uuid, Path)),
    responses((status = 200, body = DeliveryRunDto), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<DeliveryRunDto>, ApiError> {
    let run = delivery::get_run(&state.directory, &p, DeliveryRunId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &run).await?))
}

/// Replaces a planned run's details and stops (the site stays). Needs
/// `inventory.dispatch.post` at the site.
#[utoipa::path(put, path = "/api/v1/delivery-runs/{run_id}", operation_id = "replace_delivery_run", tag = "warehouse", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReplaceRunRequest,
    responses(
        (status = 200, body = DeliveryRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (not planned), VERSION_CONFLICT or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn replace(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ReplaceRunRequest>,
) -> Result<Json<DeliveryRunDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "delivery_runs.replace",
        &id.to_string(),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let input = run_input(&req.run).map_err(|e| ctx.err(e))?;
    let run = delivery::replace_run(
        &state.directory,
        &p,
        &meta,
        DeliveryRunId::from_uuid(id),
        req.expected_version,
        &input,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &run).await?))
}

/// Dispatches a planned run: in one transaction every order's packed stock moves from dispatch
/// staging into transit (`sales_dispatch`, one posting per stop). If any order is no longer
/// packed nothing moves. Needs `inventory.dispatch.post` at the site.
#[utoipa::path(post, path = "/api/v1/delivery-runs/{run_id}/dispatch", operation_id = "dispatch_delivery_run", tag = "warehouse", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = DispatchRunRequest,
    responses(
        (status = 200, body = DeliveryRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (not planned, an order no longer packed, a transfer no longer dispatched), VERSION_CONFLICT or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn dispatch(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<DispatchRunRequest>,
) -> Result<Json<DeliveryRunDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "delivery_runs.dispatch",
        &id.to_string(),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let run = delivery::dispatch_run(
        &state.directory,
        &p,
        &meta,
        DeliveryRunId::from_uuid(id),
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &run).await?))
}

/// Cancels a planned run with a reason: its stops are released and their orders stay packed,
/// ready for another run. Needs `inventory.dispatch.post` at the site.
#[utoipa::path(post, path = "/api/v1/delivery-runs/{run_id}/cancel", operation_id = "cancel_delivery_run", tag = "warehouse", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CancelRunRequest,
    responses(
        (status = 200, body = DeliveryRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (not planned), VERSION_CONFLICT or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn cancel(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CancelRunRequest>,
) -> Result<Json<DeliveryRunDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "delivery_runs.cancel",
        &id.to_string(),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let run = delivery::cancel_run(
        &state.directory,
        &p,
        &meta,
        DeliveryRunId::from_uuid(id),
        req.expected_version,
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &run).await?))
}

/// Records one stop's outcome when the driver is back (G7): delivered (issued from transit,
/// `sales_delivery`); partly delivered (the lines say what was delivered, refused or damaged,
/// the rest comes back to staging); failed (everything back to staging and the order Ready
/// again, or to quarantine when refused, G8). Damaged goes to quarantine too; expired
/// batches to the expired bucket. The last outcome completes the run. Needs
/// `inventory.dispatch.post` at the site.
#[utoipa::path(post, path = "/api/v1/delivery-runs/{run_id}/stops/{stop_no}/outcome", operation_id = "record_stop_outcome", tag = "warehouse", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("stop_no" = i32, Path), ("Idempotency-Key" = String, Header)),
    request_body = OutcomeRequest,
    responses(
        (status = 200, body = DeliveryRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (run not dispatched, stop already recorded), VERSION_CONFLICT or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: received_by, reason, failure_reason, lines, delivered_on"),
    ))]
pub async fn outcome(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, stop_no)): ApiPath<(Uuid, i32)>,
    ApiJson(req): ApiJson<OutcomeRequest>,
) -> Result<Json<DeliveryRunDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "delivery_runs.outcome",
        &format!("{id}/{stop_no}"),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let delivered_on = req
        .delivered_on
        .as_deref()
        .map(|d| date("delivered_on", d))
        .transpose()
        .map_err(|e| ctx.err(e))?;
    let collected = req
        .collected
        .as_ref()
        .map(|c| delivery::collected(&c.method, &c.amount, c.code.as_deref()))
        .transpose()
        .map_err(|e| ctx.err(e))?;
    let run = delivery::record_outcome(
        &state.directory,
        &p,
        &meta,
        DeliveryRunId::from_uuid(id),
        stop_no,
        &OutcomeInput {
            expected_version: req.expected_version,
            status: req.status.into(),
            failure_reason: req.failure_reason.map(Into::into),
            reason: req.reason.clone(),
            received_by: req.received_by.clone(),
            delivered_on,
            lines: req
                .lines
                .iter()
                .map(|l| LineReport {
                    line_no: l.line_no,
                    delivered: l.delivered,
                    refused: l.refused,
                    damaged: l.damaged,
                })
                .collect(),
            collected,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &run).await?))
}

/// Keeps the signed delivery note or a photo with a stop (G12), replacing any kept before. The
/// body is the file: a JPEG or PDF of up to 5 MiB. Needs `inventory.dispatch.post`.
#[utoipa::path(put, path = "/api/v1/delivery-runs/{run_id}/stops/{stop_no}/scan", operation_id = "put_stop_scan", tag = "warehouse", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("stop_no" = i32, Path)),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 200, body = DeliveryRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: file (not a JPEG or PDF)"),
    ))]
pub async fn put_scan(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, stop_no)): ApiPath<(Uuid, i32)>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Json<DeliveryRunDto>, ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 5 MiB, or could not be read",
            &ctx,
        )
    })?;
    let meta = p.command(ctx.request_id.clone(), None);
    let run = delivery::put_scan(
        &state.directory,
        &p,
        &meta,
        DeliveryRunId::from_uuid(id),
        stop_no,
        &body,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, &run).await?))
}

/// The kept scan of a stop.
#[utoipa::path(get, path = "/api/v1/delivery-runs/{run_id}/stops/{stop_no}/scan", operation_id = "get_stop_scan", tag = "warehouse", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("stop_no" = i32, Path)),
    responses(
        (status = 200, content_type = "application/octet-stream", body = Vec<u8>, description = "The file, as `image/jpeg` or `application/pdf`"),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_scan(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, stop_no)): ApiPath<(Uuid, i32)>,
) -> Result<impl IntoResponse, ApiError> {
    let (content_type, bytes) =
        delivery::scan(&state.directory, &p, DeliveryRunId::from_uuid(id), stop_no)
            .await
            .map_err(|e| ctx.err(e))?;
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        bytes,
    ))
}
