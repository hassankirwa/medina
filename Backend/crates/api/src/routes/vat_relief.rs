//! VAT bad-debt relief routes (finance gaps G4). Asking and recording KRA's answer:
//! `finance.manage`. Approving or rejecting: `finance.approve`, never the requester.
//! Withdrawing: the requester or finance. Reading: finance readers. Commands take an
//! `Idempotency-Key`; steps take the `expected_version`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::vat_relief::{self, ReliefAction, ReliefInput};
use medina_application::{AppError, credit};
use medina_domain::shared::ids::FinanceJournalId;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::vat_relief::{
    VatReliefDto, VatReliefRequest, VatReliefStepDto, VatReliefStepRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, Auth, idempotency_key};

/// Asks for VAT bad-debt relief on a posted write-off: the VAT in each written-off invoice
/// (its VAT times the written-off share of its gross). Ground `age`: every invoice older than
/// the setting's `relief_years`; `insolvency`: a note, and evidence on the write-off. Requires
/// `finance.manage` and the credit control setting `write_off_vat = claim_relief`.
#[utoipa::path(post, path = "/api/v1/finance/write-offs/{write_off_id}/vat-relief", operation_id = "request_vat_relief", tag = "finance", security(("bearer" = [])),
    params(("write_off_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = VatReliefRequest,
    responses(
        (status = 201, body = VatReliefDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (not posted), VAT_RELIEF_OFF, VAT_RELIEF_LIVE, RELIEF_NOT_DUE, RELIEF_EVIDENCE_REQUIRED, NO_VAT_TO_RELIEVE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `ground`, `note`"),
    ))]
pub async fn request(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<VatReliefRequest>,
) -> Result<(StatusCode, Json<VatReliefDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.vat_relief.create",
        &id.to_string(),
        &req,
    )?;
    let r = vat_relief::request(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        &ReliefInput {
            ground: req.ground.clone(),
            note: req.note.clone(),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(r.into())))
}

/// One claim. Requires `finance.read`, `finance.manage` or `finance.approve`.
#[utoipa::path(get, path = "/api/v1/finance/vat-relief/{claim_id}", operation_id = "get_vat_relief", tag = "finance", security(("bearer" = [])),
    params(("claim_id" = Uuid, Path)),
    responses((status = 200, body = VatReliefDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_one(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<VatReliefDto>, ApiError> {
    let r = vat_relief::get(&state.directory, &p, id)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Approves (the director, never the requester: posts VR-YYYY-NNNNN in the Adjustments journal,
/// Dr 2215 / Cr 6100), rejects, withdraws, or records KRA's answer: `refunded` (Dr the bank or
/// M-Pesa journal's account / Cr 2215) or `refused` (the relief entry is reversed).
#[utoipa::path(post, path = "/api/v1/finance/vat-relief/{claim_id}/{step}", operation_id = "step_vat_relief", tag = "finance", security(("bearer" = [])),
    params(("claim_id" = Uuid, Path), ("step" = VatReliefStepDto, Path), ("Idempotency-Key" = String, Header)),
    request_body = VatReliefStepRequest,
    responses(
        (status = 200, body = VatReliefDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, PERIOD_CLOSED, VAT_RELIEF_ACCOUNTS or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `comment`, `date`, `journal_id`"),
    ))]
pub async fn step(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, VatReliefStepDto)>,
    ApiJson(req): ApiJson<VatReliefStepRequest>,
) -> Result<Json<VatReliefDto>, ApiError> {
    let operation = format!(
        "finance.vat_relief.{}",
        serde_json::json!(step).as_str().unwrap_or("step")
    );
    let key = idempotency_key(&headers, &ctx, &operation, &id.to_string(), &req)?;
    let date = match req.date.as_deref() {
        Some(raw) => Some(
            credit::parse_date(raw)
                .ok_or_else(|| ctx.err(AppError::field("date", "is not a date")))?,
        ),
        None => None,
    };
    let action = match step {
        VatReliefStepDto::Approve => ReliefAction::Approve,
        VatReliefStepDto::Reject => ReliefAction::Reject,
        VatReliefStepDto::Withdraw => ReliefAction::Withdraw,
        VatReliefStepDto::Refunded => ReliefAction::Refund {
            journal: req.journal_id.map(FinanceJournalId::from_uuid),
            date,
        },
        VatReliefStepDto::Refused => ReliefAction::Refuse { date },
    };
    let r = vat_relief::step(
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
    .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}
