//! Month-end routes (plan `finance` phase 9; designs A1, A2, J3): closing months, the journal
//! summary and its export for the accounting package, and manual adjustments. Reading needs
//! `finance.read`; finance (`finance.manage`) asks to close, makes, posts and cancels
//! adjustments; the director (`finance.approve`) closes, sends back, re-opens and approves.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::context::Page;
use medina_application::month_end::{
    self, AdjustmentAction, AdjustmentInput, AdjustmentLineInput, ExportFormat, PeriodAction,
};
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceAccountId, ManualAdjustmentId, StatementLineId, SupplierId,
};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::month_end::{
    ExportFormatDto, ExportQuery, FinanceExportList, JournalSummaryDto, ManualAdjustmentDto,
    ManualAdjustmentPage, ManualAdjustmentQuery, ManualAdjustmentRequest, ManualAdjustmentStepDto,
    ManualAdjustmentStepRequest, PeriodList, PeriodStepDto, PeriodStepRequest, PeriodViewDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// The months from this one back to the first with an entry (at most three years), newest
/// first, with their status. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/periods", operation_id = "list_periods", tag = "finance", security(("bearer" = [])),
    responses(
        (status = 200, body = PeriodList),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_periods(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<PeriodList>, ApiError> {
    let items = month_end::list_periods(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(PeriodList {
        items: items.into_iter().map(Into::into).collect(),
    }))
}

/// One month (`YYYY-MM`): its status, history, figures and the close checklist. Requires
/// `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/periods/{month}", operation_id = "get_period", tag = "finance", security(("bearer" = [])),
    params(("month" = String, Path, description = "`YYYY-MM`")),
    responses(
        (status = 200, body = PeriodViewDto),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `month`"),
    ))]
pub async fn get_period(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(month): ApiPath<String>,
) -> Result<Json<PeriodViewDto>, ApiError> {
    let view = month_end::get_period(&state.directory, &p, &month)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(view.into()))
}

/// Moves a month on. `request-close` (finance) needs every blocking check passing;
/// `close` (the director, never the one who asked) checks again and stops postings into the
/// month; `send-back` (comment) returns it to open; `reopen` (reason) opens a closed month
/// when no later month is closed. A month never touched is at version 0. Requires an
/// `Idempotency-Key`; a retry returns the month.
#[utoipa::path(post, path = "/api/v1/finance/periods/{month}/{step}", operation_id = "step_period", tag = "finance", security(("bearer" = [])),
    params(("month" = String, Path, description = "`YYYY-MM`"), ("step" = PeriodStepDto, Path), ("Idempotency-Key" = String, Header)),
    request_body = PeriodStepRequest,
    responses(
        (status = 200, body = PeriodViewDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL (closing a month you asked to close)"),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, CLOSE_CHECKS (a blocking check fails), LATER_MONTH_CLOSED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `month`, `comment`"),
    ))]
pub async fn step_period(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((month, step)): ApiPath<(String, PeriodStepDto)>,
    ApiJson(req): ApiJson<PeriodStepRequest>,
) -> Result<Json<PeriodViewDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.period.step",
        &format!("{month}/{step:?}"),
        &req,
    )?;
    let action = match step {
        PeriodStepDto::RequestClose => PeriodAction::RequestClose,
        PeriodStepDto::Close => PeriodAction::Close,
        PeriodStepDto::SendBack => PeriodAction::SendBack,
        PeriodStepDto::Reopen => PeriodAction::Reopen,
    };
    let view = month_end::step_period(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &month,
        req.expected_version,
        action,
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(view.into()))
}

/// The month's summary journals: debits and credits per journal and account, with each
/// account's code in the accounting package. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/periods/{month}/summary", operation_id = "journal_summary", tag = "finance", security(("bearer" = [])),
    params(("month" = String, Path, description = "`YYYY-MM`")),
    responses(
        (status = 200, body = JournalSummaryDto),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `month`"),
    ))]
pub async fn journal_summary(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(month): ApiPath<String>,
) -> Result<Json<JournalSummaryDto>, ApiError> {
    let s = month_end::journal_summary(&state.directory, &p, &month)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(s.into()))
}

/// Downloads the month's summary journals for the accounting package (columns: month,
/// journal_code, journal_name, account_code, account_name, package_code, debit, credit,
/// entries) and keeps the export in the history. An open month's file is a preview, and the
/// history says so. Requires `finance.read`.
#[utoipa::path(post, path = "/api/v1/finance/periods/{month}/exports", operation_id = "export_journals", tag = "finance", security(("bearer" = [])),
    params(("month" = String, Path, description = "`YYYY-MM`"), ExportQuery),
    responses(
        (status = 200, description = "The summary journals (.csv or .xlsx)", content_type = "application/octet-stream", body = Vec<u8>),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `month`"),
    ))]
pub async fn export_journals(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(month): ApiPath<String>,
    ApiQuery(q): ApiQuery<ExportQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let format = match q.format {
        ExportFormatDto::Csv => ExportFormat::Csv,
        ExportFormatDto::Xlsx => ExportFormat::Xlsx,
    };
    let file =
        month_end::export_journals(&state.directory, &p, ctx.request_id.clone(), &month, format)
            .await
            .map_err(|e| ctx.err(e))?;
    Ok((
        [
            (header::CONTENT_TYPE, file.content_type.to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", file.file_name),
            ),
        ],
        file.bytes,
    ))
}

/// The month's exports, newest first. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/periods/{month}/exports", operation_id = "list_journal_exports", tag = "finance", security(("bearer" = [])),
    params(("month" = String, Path, description = "`YYYY-MM`")),
    responses(
        (status = 200, body = FinanceExportList),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `month`"),
    ))]
pub async fn list_exports(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(month): ApiPath<String>,
) -> Result<Json<FinanceExportList>, ApiError> {
    let items = month_end::list_exports(&state.directory, &p, &month)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(FinanceExportList {
        items: items.into_iter().map(Into::into).collect(),
    }))
}

/// Sends a manual adjustment for approval. Debits must equal credits; the ledger's rules
/// (active accounts, a customer on receivable lines, a supplier on payable lines, the month
/// open) are checked now. Requires `finance.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/adjustments", operation_id = "create_adjustment", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = ManualAdjustmentRequest,
    responses(
        (status = 201, body = ManualAdjustmentDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PERIOD_CLOSED, ENTRY_RULES, ADJUSTMENT_JOURNAL or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `branch_id`, `date`, `description`, `lines` (\"not balanced: debits KES …, credits KES …\"), `lines[n].…`"),
    ))]
pub async fn create_adjustment(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<ManualAdjustmentRequest>,
) -> Result<(StatusCode, Json<ManualAdjustmentDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.adjustment.create", "", &req)?;
    let input = AdjustmentInput {
        branch_id: req.branch_id.map(BranchId::from_uuid),
        date: req.date,
        description: req.description,
        statement_line_id: req.statement_line_id.map(StatementLineId::from_uuid),
        lines: req
            .lines
            .into_iter()
            .map(|l| AdjustmentLineInput {
                account_id: l.account_id.map(FinanceAccountId::from_uuid),
                customer_id: l.customer_id.map(CustomerId::from_uuid),
                supplier_id: l.supplier_id.map(SupplierId::from_uuid),
                description: l.description,
                debit: l.debit,
                credit: l.credit,
            })
            .collect(),
    };
    let a = month_end::create_adjustment(&state.directory, &p, ctx.request_id.clone(), key, &input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(a.into())))
}

/// Manual adjustments, newest first, without lines. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/adjustments", operation_id = "list_adjustments", tag = "finance", security(("bearer" = [])),
    params(ManualAdjustmentQuery),
    responses(
        (status = 200, body = ManualAdjustmentPage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_adjustments(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ManualAdjustmentQuery>,
) -> Result<Json<ManualAdjustmentPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = month_end::list_adjustments(&state.directory, &p, q.status.map(Into::into), page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ManualAdjustmentPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// One manual adjustment with its lines. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/adjustments/{adjustment_id}", operation_id = "get_adjustment", tag = "finance", security(("bearer" = [])),
    params(("adjustment_id" = Uuid, Path)),
    responses(
        (status = 200, body = ManualAdjustmentDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_adjustment(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ManualAdjustmentDto>, ApiError> {
    let a = month_end::get_adjustment(&state.directory, &p, ManualAdjustmentId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(a.into()))
}

/// Approve or send back (the director, never the maker); post to the Adjustments journal
/// (finance, never the approver); cancel (finance, until posted). Requires an
/// `Idempotency-Key`; a retry returns the adjustment.
#[utoipa::path(post, path = "/api/v1/finance/adjustments/{adjustment_id}/{step}", operation_id = "step_adjustment", tag = "finance", security(("bearer" = [])),
    params(("adjustment_id" = Uuid, Path), ("step" = ManualAdjustmentStepDto, Path), ("Idempotency-Key" = String, Header)),
    request_body = ManualAdjustmentStepRequest,
    responses(
        (status = 200, body = ManualAdjustmentDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, PERIOD_CLOSED, ENTRY_RULES or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `comment`"),
    ))]
pub async fn step_adjustment(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, ManualAdjustmentStepDto)>,
    ApiJson(req): ApiJson<ManualAdjustmentStepRequest>,
) -> Result<Json<ManualAdjustmentDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.adjustment.step",
        &format!("{id}/{step:?}"),
        &req,
    )?;
    let action = match step {
        ManualAdjustmentStepDto::Approve => AdjustmentAction::Approve,
        ManualAdjustmentStepDto::Reject => AdjustmentAction::Reject,
        ManualAdjustmentStepDto::Post => AdjustmentAction::Post,
        ManualAdjustmentStepDto::Cancel => AdjustmentAction::Cancel,
    };
    let a = month_end::step_adjustment(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        ManualAdjustmentId::from_uuid(id),
        req.expected_version,
        action,
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(a.into()))
}
