//! Credit note routes (plan `finance` phase 7.5; design F4; gate Q2). Raising: `finance.manage`
//! for any reason, or `finance.credit_note.raise` at the invoice's site for damage or a short
//! delivery. Approving or sending back: `finance.approve`, never the maker. Reading: finance
//! readers see every note, a raiser the notes of their sites. Commands take an
//! `Idempotency-Key`; changes take the `expected_version` last read.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::credit_notes::{self, CreditNoteInput};
use medina_application::ports::credit_notes::CreditNoteFilter;
use medina_domain::shared::ids::{CustomerId, SalesInvoiceId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::credit_notes::{
    CreateCreditNoteRequest, CreditNoteDto, CreditNotePage, CreditNoteQuery, CreditNoteStepDto,
    CreditNoteStepRequest, UpdateCreditNoteRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// Credit notes, newest first, by status, customer or invoice. Requires `finance.read` (all)
/// or `finance.credit_note.raise` (your sites).
#[utoipa::path(get, path = "/api/v1/finance/credit-notes", operation_id = "list_credit_notes", tag = "finance", security(("bearer" = [])),
    params(CreditNoteQuery),
    responses((status = 200, body = CreditNotePage), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn list_notes(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<CreditNoteQuery>,
) -> Result<Json<CreditNotePage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = CreditNoteFilter {
        status: q.status.map(Into::into),
        customer: q.customer_id.map(CustomerId::from_uuid),
        invoice: q.invoice_id.map(SalesInvoiceId::from_uuid),
        sites: None,
    };
    let result = credit_notes::list(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(CreditNotePage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Raises a draft credit note on an issued invoice: units off lines for damage or a short
/// delivery, or an amount for a price correction (finance only). What is credited never passes
/// what was invoiced, counting every live note. Requires an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/credit-notes", operation_id = "create_credit_note", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CreateCreditNoteRequest,
    responses(
        (status = 201, body = CreditNoteDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN: no raising right here, or a price correction by a supervisor"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (the invoice is not issued), CREDIT_EXCEEDS_INVOICE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field (`lines[0].quantity`)"),
    ))]
pub async fn create_note(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreateCreditNoteRequest>,
) -> Result<(StatusCode, Json<CreditNoteDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.credit_note.create", "", &req)?;
    let note = credit_notes::raise(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        SalesInvoiceId::from_uuid(req.invoice_id),
        &CreditNoteInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(note.into())))
}

/// One credit note with its lines. Same permissions as the list.
#[utoipa::path(get, path = "/api/v1/finance/credit-notes/{credit_note_id}", operation_id = "get_credit_note", tag = "finance", security(("bearer" = [])),
    params(("credit_note_id" = Uuid, Path)),
    responses((status = 200, body = CreditNoteDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_note(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CreditNoteDto>, ApiError> {
    let note = credit_notes::get(&state.directory, &p, id)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(note.into()))
}

/// Edits a draft or sent-back note (reason, note, lines as a set). Only its maker.
#[utoipa::path(patch, path = "/api/v1/finance/credit-notes/{credit_note_id}", operation_id = "update_credit_note", tag = "finance", security(("bearer" = [])),
    params(("credit_note_id" = Uuid, Path)),
    request_body = UpdateCreditNoteRequest,
    responses(
        (status = 200, body = CreditNoteDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE or CREDIT_EXCEEDS_INVOICE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_note(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UpdateCreditNoteRequest>,
) -> Result<Json<CreditNoteDto>, ApiError> {
    let note = credit_notes::update(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        id,
        req.expected_version,
        &CreditNoteInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(note.into()))
}

/// Submits (the maker), approves and posts or sends back (the director, never the maker), or
/// cancels (the maker or finance) a credit note. Approval posts CN-YYYY-NNNNN on today's date
/// and applies it to the invoice up to what is still due; the rest stays on account.
#[utoipa::path(post, path = "/api/v1/finance/credit-notes/{credit_note_id}/{step}", operation_id = "step_credit_note", tag = "finance", security(("bearer" = [])),
    params(("credit_note_id" = Uuid, Path), ("step" = CreditNoteStepDto, Path), ("Idempotency-Key" = String, Header)),
    request_body = CreditNoteStepRequest,
    responses(
        (status = 200, body = CreditNoteDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, PERIOD_CLOSED, INVOICE_ACCOUNTS or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `comment` (required to send back or cancel)"),
    ))]
pub async fn step_note(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, CreditNoteStepDto)>,
    ApiJson(req): ApiJson<CreditNoteStepRequest>,
) -> Result<Json<CreditNoteDto>, ApiError> {
    let operation = format!(
        "finance.credit_note.{}",
        serde_json::json!(step).as_str().unwrap_or("step")
    );
    let key = idempotency_key(&headers, &ctx, &operation, &id.to_string(), &req)?;
    let note = credit_notes::step(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        step.into(),
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(note.into()))
}
