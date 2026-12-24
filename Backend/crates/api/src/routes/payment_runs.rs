//! Supplier payment run routes (plan `finance` phase 4.3; designs P3, P3p; ADR 0017). Reading
//! needs `finance.read`; proposing, cancelling and marking paid need `finance.manage`;
//! approving or sending back needs `finance.approve`, never by the proposer.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::context::Page;
use medina_application::payment_runs::{self, NewRunInput};
use medina_domain::shared::ids::{FinanceJournalId, PaymentRunId, SupplierBillId, SupplierId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::payment_runs::{
    CreateRunRequest, PayableBillDto, PayableQuery, PaymentRunDto, RunPage, RunQuery, RunStepDto,
    RunStepRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::remittance_pdf;
use crate::routes::finance::iso_date;

/// Posted bills still owed and on no open run, oldest due first: what a run can pay.
/// Requires `finance.manage`.
#[utoipa::path(get, path = "/api/v1/finance/payment-runs/payable-bills", operation_id = "list_payable_bills", tag = "finance", security(("bearer" = [])),
    params(PayableQuery),
    responses(
        (status = 200, body = Vec<PayableBillDto>),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `due_by`"),
    ))]
pub async fn payable_bills(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PayableQuery>,
) -> Result<Json<Vec<PayableBillDto>>, ApiError> {
    let due_by = q
        .due_by
        .as_deref()
        .map(|d| iso_date(&ctx, "due_by", d))
        .transpose()?;
    let bills = payment_runs::payable_bills(&state.directory, &p, due_by)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(bills.into_iter().map(Into::into).collect()))
}

/// Payment runs, newest first. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/payment-runs", operation_id = "list_payment_runs", tag = "finance", security(("bearer" = [])),
    params(RunQuery),
    responses(
        (status = 200, body = RunPage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_runs(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<RunQuery>,
) -> Result<Json<RunPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = payment_runs::list_runs(&state.directory, &p, q.status.map(Into::into), page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(RunPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Proposes a payment run: the bills picked (or every bill due by `due_by`), each for its whole
/// balance due, paid from a bank or M-Pesa journal on `pay_date`. Numbered PR-<year>-<n>; the
/// director approves it. Requires `finance.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/payment-runs", operation_id = "create_payment_run", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CreateRunRequest,
    responses(
        (status = 201, body = PaymentRunDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NOTHING_DUE, ON_ANOTHER_RUN, RUN_BALANCE_CHANGED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `journal_id`, `bill_ids` (not posted, owes nothing, due later, on another run), dates, `note`"),
    ))]
pub async fn create_run(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreateRunRequest>,
) -> Result<(StatusCode, Json<PaymentRunDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.payment_run.create", "", &req)?;
    let pay_date = iso_date(&ctx, "pay_date", &req.pay_date)?;
    let due_by = iso_date(&ctx, "due_by", &req.due_by)?;
    let run = payment_runs::propose_run(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &NewRunInput {
            journal: FinanceJournalId::from_uuid(req.journal_id),
            pay_date,
            due_by,
            bills: req
                .bill_ids
                .as_ref()
                .map(|ids| ids.iter().copied().map(SupplierBillId::from_uuid).collect()),
            note: req.note.clone(),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(run.into())))
}

/// One payment run with its suppliers and bills. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/payment-runs/{run_id}", operation_id = "get_payment_run", tag = "finance", security(("bearer" = [])),
    params(("run_id" = Uuid, Path)),
    responses(
        (status = 200, body = PaymentRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_run(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PaymentRunDto>, ApiError> {
    let run = payment_runs::get_run(&state.directory, &p, PaymentRunId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

/// Moves a run on:
/// - `approve` it, or `reject` it (send it back) with a `comment` (`finance.approve`, never its
///   proposer); a run sent back frees its bills;
/// - `cancel` a run not yet paid, with a `comment` as the reason (`finance.manage`);
/// - `pay` an approved run (`finance.manage`, not its approver): one payment entry per supplier
///   on the pay date, matched to each bill.
///
/// Requires an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/payment-runs/{run_id}/{step}", operation_id = "step_payment_run", tag = "finance", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("step" = RunStepDto, Path), ("Idempotency-Key" = String, Header)),
    request_body = RunStepRequest,
    responses(
        (status = 200, body = PaymentRunDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, RUN_NEEDS_APPROVAL, RUN_BALANCE_CHANGED, RUN_ACCOUNTS, PERIOD_CLOSED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `comment`"),
    ))]
pub async fn step_run(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, RunStepDto)>,
    ApiJson(req): ApiJson<RunStepRequest>,
) -> Result<Json<PaymentRunDto>, ApiError> {
    let operation = match step {
        RunStepDto::Approve => "finance.payment_run.approve",
        RunStepDto::Reject => "finance.payment_run.reject",
        RunStepDto::Cancel => "finance.payment_run.cancel",
        RunStepDto::Pay => "finance.payment_run.pay",
    };
    let key = idempotency_key(&headers, &ctx, operation, &id.to_string(), &req)?;
    let id = PaymentRunId::from_uuid(id);
    let dir = &state.directory;
    let rid = ctx.request_id.clone();
    let v = req.expected_version;
    let comment = req.comment.as_deref();
    let run = match step {
        RunStepDto::Approve => {
            payment_runs::decide_run(dir, &p, rid, key, id, v, true, comment).await
        }
        RunStepDto::Reject => {
            payment_runs::decide_run(dir, &p, rid, key, id, v, false, comment).await
        }
        RunStepDto::Cancel => payment_runs::cancel_run(dir, &p, rid, key, id, v, comment).await,
        RunStepDto::Pay => {
            let refs: Vec<(SupplierId, String)> = req
                .references
                .iter()
                .flatten()
                .map(|r| (SupplierId::from_uuid(r.supplier_id), r.reference.clone()))
                .collect();
            payment_runs::pay_run(dir, &p, rid, key, id, v, &refs).await
        }
    }
    .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

/// The remittance advice of one supplier of a paid run, as a PDF to download or send.
/// Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/payment-runs/{run_id}/suppliers/{supplier_id}/remittance", operation_id = "payment_run_remittance", tag = "finance", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("supplier_id" = Uuid, Path)),
    responses(
        (status = 200, description = "The remittance advice (.pdf)", content_type = "application/pdf", body = Vec<u8>),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "RUN_NOT_PAID"),
    ))]
pub async fn remittance(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, supplier)): ApiPath<(Uuid, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    let (run, s) = payment_runs::remittance(
        &state.directory,
        &p,
        PaymentRunId::from_uuid(id),
        SupplierId::from_uuid(supplier),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let mark = medina_application::compliance::status(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?
        .watermark;
    let bytes = remittance_pdf::render_marked(&run, &s, mark);
    let name = format!(
        "attachment; filename=\"remittance-{}-{}.pdf\"",
        run.code, s.supplier_code
    )
    .replace(|c: char| !c.is_ascii() || c.is_ascii_control(), "_");
    Ok((
        [
            (header::CONTENT_TYPE, "application/pdf".to_owned()),
            (header::CONTENT_DISPOSITION, name),
        ],
        bytes,
    ))
}
