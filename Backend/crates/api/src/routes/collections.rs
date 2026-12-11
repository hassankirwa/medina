//! Collections routes (plan `finance` 8.5; designs F11, F11p) and the credit profile (8.6;
//! F10b). The worklist, promises and notes are read by `finance.collections` holders and
//! finance readers; assigning, promising and noting need `finance.collections`, and promises
//! and notes an `Idempotency-Key`. Calls and follow-ups are Telesales' calls and callbacks with
//! `purpose = collections`. The credit profile is for finance readers and credit staff
//! (BD-51).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::collections::{self, NoteInput, PromiseInput, WorklistQuery as Query};
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::names::Names;
use medina_application::receivables;
use medina_domain::shared::ids::{BranchId, CallId, CustomerId, UserId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::collections::{
    AssignRequest, AssignmentDto, CollectionNoteDto, CollectionNoteList, CollectorDto,
    CollectorList, CreditProfileDto, NoteRequest, PromiseDto, PromiseList, PromiseRequest,
    WorklistPageDto, WorklistQuery, WorklistRowDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::routes::finance::iso_date;

async fn names_of(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    users: Vec<UserId>,
) -> Result<Names, ApiError> {
    names::for_users(&state.directory, p, users)
        .await
        .map_err(|e| ctx.err(e))
}

/// The collections worklist: customers with something overdue or a current promise open,
/// broken or partly kept, most at stake first (overdue amount × days of the oldest overdue
/// invoice). Requires `finance.collections` or a finance reader.
#[utoipa::path(get, path = "/api/v1/finance/collections", operation_id = "collections_worklist", tag = "finance", security(("bearer" = [])),
    params(WorklistQuery),
    responses(
        (status = 200, body = WorklistPageDto),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `limit`"),
    ))]
pub async fn worklist(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<WorklistQuery>,
) -> Result<Json<WorklistPageDto>, ApiError> {
    let page = collections::worklist(
        &state.directory,
        &p,
        &Query {
            assignee: q.assignee_id.map(UserId::from_uuid),
            branch: q.branch_id.map(BranchId::from_uuid),
            broken_only: q.broken_only.unwrap_or(false),
            band: q.band.map(Into::into),
            limit: q.limit,
            offset: q.offset,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let users = page
        .items
        .iter()
        .flat_map(|r| {
            r.assignee_id
                .into_iter()
                .chain(r.promise.as_ref().map(|p| p.created_by))
        })
        .collect();
    let names = names_of(&state, &ctx, &p, users).await?;
    Ok(Json(WorklistPageDto {
        total: page.total,
        items: page
            .items
            .into_iter()
            .map(|r| WorklistRowDto::named(r, &names))
            .collect(),
    }))
}

/// The people a customer's collections may be assigned to: active members holding
/// `finance.collections`, by name. Requires `finance.collections` or a finance reader.
#[utoipa::path(get, path = "/api/v1/finance/collectors", operation_id = "list_collectors", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = CollectorList), (status = 403, body = ErrorBody)))]
pub async fn list_collectors(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<CollectorList>, ApiError> {
    let items = collections::collectors(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(CollectorList {
        items: items
            .into_iter()
            .map(|c| CollectorDto {
                user_id: c.user_id.as_uuid(),
                name: c.name,
            })
            .collect(),
    }))
}

/// Assigns the customer's collections to a person holding `finance.collections`, or to nobody
/// (`assignee_id` null). Requires `finance.collections`. Audited.
#[utoipa::path(put, path = "/api/v1/finance/collections/customers/{customer_id}/assignee", operation_id = "assign_collections", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    request_body = AssignRequest,
    responses(
        (status = 200, body = AssignmentDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `assignee_id`"),
    ))]
pub async fn assign(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(customer): ApiPath<Uuid>,
    ApiJson(req): ApiJson<AssignRequest>,
) -> Result<Json<AssignmentDto>, ApiError> {
    let meta = p.command(ctx.request_id.clone(), None);
    let changed = collections::assign(
        &state.directory,
        &p,
        &meta,
        CustomerId::from_uuid(customer),
        req.assignee_id.map(UserId::from_uuid),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(AssignmentDto {
        customer_id: customer,
        assignee_id: req.assignee_id,
        changed,
    }))
}

/// The customer's promises to pay, the current one first, then newest first (at most 50).
#[utoipa::path(get, path = "/api/v1/finance/collections/customers/{customer_id}/promises", operation_id = "list_promises", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    responses((status = 200, body = PromiseList), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list_promises(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(customer): ApiPath<Uuid>,
) -> Result<Json<PromiseList>, ApiError> {
    let items = collections::promises(&state.directory, &p, CustomerId::from_uuid(customer))
        .await
        .map_err(|e| ctx.err(e))?;
    let names = names_of(
        &state,
        &ctx,
        &p,
        items.iter().map(|x| x.created_by).collect(),
    )
    .await?;
    Ok(Json(PromiseList {
        items: items
            .into_iter()
            .map(|x| PromiseDto::named(x, &names))
            .collect(),
    }))
}

/// Records a promise to pay an amount by a date at most 30 days ahead. The customer's current
/// promise is replaced (superseded when still open). Requires `finance.collections` and an
/// `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/collections/customers/{customer_id}/promises", operation_id = "record_promise", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = PromiseRequest,
    responses(
        (status = 201, body = PromiseDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (another promise was just recorded) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `amount`, `due_on`, `call_id`, `note`"),
    ))]
pub async fn record_promise(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(customer): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PromiseRequest>,
) -> Result<(StatusCode, Json<PromiseDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.promises.record",
        &customer.to_string(),
        &req,
    )?;
    let due_on = iso_date(&ctx, "due_on", &req.due_on)?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let promise = collections::record_promise(
        &state.directory,
        &p,
        &meta,
        &PromiseInput {
            customer: CustomerId::from_uuid(customer),
            amount: req.amount,
            due_on,
            call: req.call_id.map(CallId::from_uuid),
            note: req.note,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names_of(&state, &ctx, &p, vec![promise.created_by]).await?;
    Ok((
        StatusCode::CREATED,
        Json(PromiseDto::named(promise, &names)),
    ))
}

/// The customer's collection notes, newest first (at most 100).
#[utoipa::path(get, path = "/api/v1/finance/collections/customers/{customer_id}/notes", operation_id = "list_collection_notes", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    responses((status = 200, body = CollectionNoteList), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list_notes(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(customer): ApiPath<Uuid>,
) -> Result<Json<CollectionNoteList>, ApiError> {
    let items = collections::notes(&state.directory, &p, CustomerId::from_uuid(customer))
        .await
        .map_err(|e| ctx.err(e))?;
    let names = names_of(
        &state,
        &ctx,
        &p,
        items.iter().map(|x| x.created_by).collect(),
    )
    .await?;
    Ok(Json(CollectionNoteList {
        items: items
            .into_iter()
            .map(|x| CollectionNoteDto::named(x, &names))
            .collect(),
    }))
}

/// Adds a collection note (append-only); `suggests_write_off` asks finance to consider one.
/// Requires `finance.collections` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/collections/customers/{customer_id}/notes", operation_id = "add_collection_note", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = NoteRequest,
    responses(
        (status = 201, body = CollectionNoteDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `body`, `call_id`"),
    ))]
pub async fn add_note(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(customer): ApiPath<Uuid>,
    ApiJson(req): ApiJson<NoteRequest>,
) -> Result<(StatusCode, Json<CollectionNoteDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.collection_notes.add",
        &customer.to_string(),
        &req,
    )?;
    let meta = p.command(ctx.request_id.clone(), Some(key));
    let note = collections::add_note(
        &state.directory,
        &p,
        &meta,
        &NoteInput {
            customer: CustomerId::from_uuid(customer),
            body: req.body,
            suggests_write_off: req.suggests_write_off,
            call: req.call_id.map(CallId::from_uuid),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names_of(&state, &ctx, &p, vec![note.created_by]).await?;
    Ok((
        StatusCode::CREATED,
        Json(CollectionNoteDto::named(note, &names)),
    ))
}

/// A customer's credit profile today (Nairobi): exposure and ageing, how they pay (average
/// days to pay, invoices paid late in 12 months, the last payment including a bounced one,
/// the oldest overdue invoice, the current promise), what the credit rules found, the
/// suggested limit (when a credit control value is in force) and the hold history. Finance
/// readers and credit staff only (BD-51).
#[utoipa::path(get, path = "/api/v1/finance/receivables/customers/{customer_id}/credit-profile", operation_id = "credit_profile", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    responses((status = 200, body = CreditProfileDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn credit_profile(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(customer): ApiPath<Uuid>,
) -> Result<Json<CreditProfileDto>, ApiError> {
    let profile =
        receivables::credit_profile(&state.directory, &p, CustomerId::from_uuid(customer))
            .await
            .map_err(|e| ctx.err(e))?;
    let users = profile
        .history
        .iter()
        .filter_map(|c| c.changed_by)
        .chain(profile.promise.as_ref().map(|x| x.created_by))
        .collect();
    let names = names_of(&state, &ctx, &p, users).await?;
    Ok(Json(CreditProfileDto::named(profile, &names)))
}
