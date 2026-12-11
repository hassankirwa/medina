//! Write-off routes (plan `finance` phase 8.4; design F12; gate Q2, Q3). Requesting and adding
//! evidence: `finance.manage`. Approving or rejecting: `finance.approve`, never the requester.
//! Withdrawing: the requester or finance. Reversing a posted one: `finance.manage`. Reading:
//! finance readers. Commands take an `Idempotency-Key`; steps take the `expected_version`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::context::Page;
use medina_application::ports::write_offs::WriteOffFilter;
use medina_application::write_offs::{self, WriteOffInput};
use medina_application::{AppError, credit};
use medina_domain::shared::ids::CustomerId;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::write_offs::{
    CreateWriteOffRequest, EvidenceUploadQuery, WriteOffDto, WriteOffPage, WriteOffQuery,
    WriteOffStepDto, WriteOffStepRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// Write-offs, newest first, by status or customer. Requires `finance.read`, `finance.manage`
/// or `finance.approve`.
#[utoipa::path(get, path = "/api/v1/finance/write-offs", operation_id = "list_write_offs", tag = "finance", security(("bearer" = [])),
    params(WriteOffQuery),
    responses((status = 200, body = WriteOffPage), (status = 403, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<WriteOffQuery>,
) -> Result<Json<WriteOffPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = WriteOffFilter {
        customer: q.customer_id.map(CustomerId::from_uuid),
        status: q.status.map(Into::into),
    };
    let result = write_offs::list(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(WriteOffPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Requests a write-off of open invoices of one customer, each up to what is still due, with a
/// reason. The director approves it. Requires `finance.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/write-offs", operation_id = "create_write_off", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CreateWriteOffRequest,
    responses(
        (status = 201, body = WriteOffDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`, `lines`, `lines[i].line_id` (not an open invoice of the customer, or twice), `lines[i].amount` (zero or more than is due)"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreateWriteOffRequest>,
) -> Result<(StatusCode, Json<WriteOffDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.write_off.create", "", &req)?;
    let w = write_offs::request(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &WriteOffInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(w.into())))
}

/// One write-off with its invoices and evidence. Requires a finance reader.
#[utoipa::path(get, path = "/api/v1/finance/write-offs/{write_off_id}", operation_id = "get_write_off", tag = "finance", security(("bearer" = [])),
    params(("write_off_id" = Uuid, Path)),
    responses((status = 200, body = WriteOffDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_one(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<WriteOffDto>, ApiError> {
    let w = write_offs::get(&state.directory, &p, id)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(w.into()))
}

/// Approves and posts or rejects (the director, never the requester), withdraws (the requester
/// or finance) or reverses (finance, with the reason in `comment`) a write-off. Approval posts
/// WO-YYYY-NNNNN in the Adjustments journal on today's date: Dr 6100 Bad debts, Cr 1100
/// Receivables per invoice, each matched; a reversal re-opens the invoices.
#[utoipa::path(post, path = "/api/v1/finance/write-offs/{write_off_id}/{step}", operation_id = "step_write_off", tag = "finance", security(("bearer" = [])),
    params(("write_off_id" = Uuid, Path), ("step" = WriteOffStepDto, Path), ("Idempotency-Key" = String, Header)),
    request_body = WriteOffStepRequest,
    responses(
        (status = 200, body = WriteOffDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, PERIOD_CLOSED, WRITE_OFF_EXCEEDS_DUE, WRITE_OFF_ACCOUNTS, VAT_RELIEF_LIVE (reversing with a live VAT relief claim) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `comment` (required to reject or reverse), `date`"),
    ))]
pub async fn step(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, WriteOffStepDto)>,
    ApiJson(req): ApiJson<WriteOffStepRequest>,
) -> Result<Json<WriteOffDto>, ApiError> {
    let operation = format!(
        "finance.write_off.{}",
        serde_json::json!(step).as_str().unwrap_or("step")
    );
    let key = idempotency_key(&headers, &ctx, &operation, &id.to_string(), &req)?;
    let w = match step.action() {
        Some(action) => {
            write_offs::step(
                &state.directory,
                &p,
                ctx.request_id.clone(),
                key,
                id,
                req.expected_version,
                action,
                req.comment.as_deref(),
            )
            .await
        }
        None => {
            let date = match req.date.as_deref() {
                Some(raw) => Some(
                    credit::parse_date(raw)
                        .ok_or_else(|| ctx.err(AppError::field("date", "is not a date")))?,
                ),
                None => None,
            };
            write_offs::reverse(
                &state.directory,
                &p,
                ctx.request_id.clone(),
                key,
                id,
                req.expected_version,
                date,
                req.comment.as_deref().unwrap_or(""),
            )
            .await
        }
    }
    .map_err(|e| ctx.err(e))?;
    Ok(Json(w.into()))
}

/// Keeps a piece of evidence with a requested or posted write-off (evidence for VAT relief): the body is the file (PDF, JPEG or
/// PNG, read from its bytes; up to 10 MiB); at most 5. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/write-offs/{write_off_id}/evidence", operation_id = "upload_write_off_evidence", tag = "finance", security(("bearer" = [])),
    params(("write_off_id" = Uuid, Path), EvidenceUploadQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, body = WriteOffDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (not requested or posted) or EVIDENCE_LIMIT"),
        (status = 413, body = ErrorBody, description = "Over 10 MiB"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `file` (empty, or not PDF, JPEG or PNG), `file_name`"),
    ))]
pub async fn upload_evidence(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<EvidenceUploadQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<(StatusCode, Json<WriteOffDto>), ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 10 MiB, or could not be read",
            &ctx,
        )
    })?;
    let w = write_offs::add_evidence(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        id,
        &q.file_name,
        &body,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(w.into())))
}

fn header_file_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Downloads a piece of evidence. Requires a finance reader.
#[utoipa::path(get, path = "/api/v1/finance/write-offs/{write_off_id}/evidence/{evidence_id}", operation_id = "download_write_off_evidence", tag = "finance", security(("bearer" = [])),
    params(("write_off_id" = Uuid, Path), ("evidence_id" = Uuid, Path)),
    responses(
        (status = 200, content_type = "application/octet-stream", body = Vec<u8>, description = "The file, as `application/pdf`, `image/jpeg` or `image/png`"),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn download_evidence(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, evidence)): ApiPath<(Uuid, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    let (e, bytes) = write_offs::evidence(&state.directory, &p, id, evidence)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((
        [
            (header::CONTENT_TYPE, e.content_type.clone()),
            (
                header::CONTENT_DISPOSITION,
                format!(
                    "attachment; filename=\"{}\"",
                    header_file_name(&e.file_name)
                ),
            ),
        ],
        bytes,
    ))
}
