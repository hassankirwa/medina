//! M-Pesa and bank statement routes and the cheque register (plan `finance` phase 6; designs
//! F7, F8; file layouts in `docs/statement_files.md`). Reading needs `finance.read`; importing,
//! matching, setting aside, bouncing and cheque steps need `finance.manage`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::ports::statement_matching::{ChequeStep, LineFilter};
use medina_application::statement_matching;
use medina_domain::shared::ids::{
    CustomerId, CustomerPaymentId, FinanceJournalId, FinanceLineId, StatementImportId,
    StatementLineId,
};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::statements::{
    ChequeDto, ChequePage, ChequeQuery, ChequeStepDto, ChequeStepRequest, StatementFileLineDto,
    StatementImportDto, StatementImportPage, StatementImportPageQuery, StatementImportQuery,
    StatementLineBounceRequest, StatementLineMatchRequest, StatementLinePage, StatementLineQuery,
    StatementLineSetAsideRequest, StatementLineSplitRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// Imports an M-Pesa or bank statement into its journal (the body: .csv, .xlsx or .xls, up to
/// 10 MiB and 5,000 lines; layouts in `docs/statement_files.md`). A line already imported on
/// the journal is skipped, so overlapping statements are fine. Each new line is matched:
/// a payment already recorded with its reference is linked; one naming a customer's code (the
/// M-Pesa account number, or `CUS-…` in the bank details) becomes that customer's payment at
/// once, oldest invoice first; a payer phone that is a customer contact, or a customer's name
/// in the bank details, is suggested; money out naming a cheque a customer paid with is
/// suggested as a bounce. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/statement-imports", operation_id = "import_statement", tag = "finance", security(("bearer" = [])),
    params(StatementImportQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, body = StatementImportDto),
        (status = 403, body = ErrorBody),
        (status = 413, body = ErrorBody, description = "Over 10 MiB"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `journal_id`, `file_name`, `file`, or `columns.<field>` when a required column is missing"),
    ))]
pub async fn import_statement(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<StatementImportQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<(StatusCode, Json<StatementImportDto>), ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 10 MiB, or could not be read",
            &ctx,
        )
    })?;
    let result = statement_matching::import_statement(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        FinanceJournalId::from_uuid(q.journal_id),
        &q.file_name,
        &body,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(result.into())))
}

/// Statement files imported, newest first, without lines. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/statement-imports", operation_id = "list_statement_imports", tag = "finance", security(("bearer" = [])),
    params(StatementImportPageQuery),
    responses(
        (status = 200, body = StatementImportPage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_imports(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<StatementImportPageQuery>,
) -> Result<Json<StatementImportPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = statement_matching::list_imports(
        &state.directory,
        &p,
        q.journal_id.map(FinanceJournalId::from_uuid),
        page,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(StatementImportPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// One statement file with the lines it brought in. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/statement-imports/{import_id}", operation_id = "get_statement_import", tag = "finance", security(("bearer" = [])),
    params(("import_id" = Uuid, Path)),
    responses(
        (status = 200, body = StatementImportDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_import(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<StatementImportDto>, ApiError> {
    let result =
        statement_matching::get_import(&state.directory, &p, StatementImportId::from_uuid(id))
            .await
            .map_err(|e| ctx.err(e))?;
    Ok(Json(result.into()))
}

/// Statement lines, newest first: the matching queue by journal and status. Requires
/// `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/statement-lines", operation_id = "list_statement_lines", tag = "finance", security(("bearer" = [])),
    params(StatementLineQuery),
    responses(
        (status = 200, body = StatementLinePage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_lines(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<StatementLineQuery>,
) -> Result<Json<StatementLinePage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = LineFilter {
        journal: q.journal_id.map(FinanceJournalId::from_uuid),
        import: q.import_id.map(StatementImportId::from_uuid),
        status: q.status.map(Into::into),
    };
    let result = statement_matching::list_lines(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(StatementLinePage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// One statement line. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/statement-lines/{line_id}", operation_id = "get_statement_line", tag = "finance", security(("bearer" = [])),
    params(("line_id" = Uuid, Path)),
    responses(
        (status = 200, body = StatementFileLineDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<StatementFileLineDto>, ApiError> {
    let line = statement_matching::get_line(&state.directory, &p, StatementLineId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(line.into()))
}

/// Matches a line of money in to a customer (blank: the suggested one). A payment recorded
/// earlier with the line's reference, amount and customer is linked; otherwise the customer's
/// payment is recorded in the statement's journal, dated the line's date, with its reference,
/// allocated to the invoices given (blank: oldest first). Requires `finance.manage` and an
/// `Idempotency-Key`; a retry returns the matched line.
#[utoipa::path(post, path = "/api/v1/finance/statement-lines/{line_id}/match", operation_id = "match_statement_line", tag = "finance", security(("bearer" = [])),
    params(("line_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = StatementLineMatchRequest,
    responses(
        (status = 200, body = StatementFileLineDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (already decided), NOT_MONEY_IN, LINE_PARTLY_MATCHED (split what is open), DUPLICATE_REFERENCE, PAYMENT_ALREADY_MATCHED, MATCH_TOO_LARGE, PERIOD_CLOSED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `customer_id`, `allocations…`"),
    ))]
pub async fn match_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<StatementLineMatchRequest>,
) -> Result<Json<StatementFileLineDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.statement_line.match",
        &id.to_string(),
        &req,
    )?;
    let allocations = req.allocations.map(|a| {
        a.into_iter()
            .map(|a| (FinanceLineId::from_uuid(a.line_id), a.amount))
            .collect()
    });
    let line = statement_matching::match_line(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        StatementLineId::from_uuid(id),
        req.expected_version,
        req.customer_id.map(CustomerId::from_uuid),
        allocations,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(line.into()))
}

/// Splits a line of money in across customers (finance gaps G3): one payment per customer in
/// the statement's journal, dated the line's date, with its reference, oldest invoice first,
/// all recorded with the line in one transaction. The amounts add up to what is open on the
/// line. Requires `finance.manage` and an `Idempotency-Key`; a retry returns the matched line.
#[utoipa::path(post, path = "/api/v1/finance/statement-lines/{line_id}/split", operation_id = "split_statement_line", tag = "finance", security(("bearer" = [])),
    params(("line_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = StatementLineSplitRequest,
    responses(
        (status = 200, body = StatementFileLineDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (already decided), NOT_MONEY_IN, SPLIT_NOT_WHOLE, PERIOD_CLOSED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `parts`, `parts[n].customer_id`, `parts[n].amount`, `customer_id`"),
    ))]
pub async fn split_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<StatementLineSplitRequest>,
) -> Result<Json<StatementFileLineDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.statement_line.split",
        &id.to_string(),
        &req,
    )?;
    let parts = req
        .parts
        .into_iter()
        .map(|p| (CustomerId::from_uuid(p.customer_id), p.amount))
        .collect();
    let line = statement_matching::split_line(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        StatementLineId::from_uuid(id),
        req.expected_version,
        parts,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(line.into()))
}

/// Confirms that a line of money out returned the suggested cheque: the cheque payment is
/// reversed (dated the line's date) and the line marked bounced; the customer owes the
/// invoices again. Requires `finance.manage`; a retry returns the bounced line.
#[utoipa::path(post, path = "/api/v1/finance/statement-lines/{line_id}/bounce", operation_id = "bounce_statement_line", tag = "finance", security(("bearer" = [])),
    params(("line_id" = Uuid, Path)),
    request_body = StatementLineBounceRequest,
    responses(
        (status = 200, body = StatementFileLineDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, NOT_A_BOUNCE or PERIOD_CLOSED"),
    ))]
pub async fn bounce_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<StatementLineBounceRequest>,
) -> Result<Json<StatementFileLineDto>, ApiError> {
    let line = statement_matching::bounce_line(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        StatementLineId::from_uuid(id),
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(line.into()))
}

/// Sets a line aside with a reason: it is no customer's money (bank charges, a transfer
/// between accounts). Requires `finance.manage`; a retry returns the line.
#[utoipa::path(post, path = "/api/v1/finance/statement-lines/{line_id}/set-aside", operation_id = "set_aside_statement_line", tag = "finance", security(("bearer" = [])),
    params(("line_id" = Uuid, Path)),
    request_body = StatementLineSetAsideRequest,
    responses(
        (status = 200, body = StatementFileLineDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE or LINE_PARTLY_MATCHED"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn set_aside(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<StatementLineSetAsideRequest>,
) -> Result<Json<StatementFileLineDto>, ApiError> {
    let line = statement_matching::set_aside(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        StatementLineId::from_uuid(id),
        req.expected_version,
        req.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(line.into()))
}

/// The cheque register, newest first: received, banked, cleared or bounced. Requires
/// `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/cheques", operation_id = "list_cheques", tag = "finance", security(("bearer" = [])),
    params(ChequeQuery),
    responses(
        (status = 200, body = ChequePage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_cheques(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ChequeQuery>,
) -> Result<Json<ChequePage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = statement_matching::cheques(&state.directory, &p, q.open.unwrap_or(false), page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ChequePage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Records that a cheque was `banked`, or `cleared` (after it was banked), on a date (blank:
/// today). Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/cheques/{payment_id}/{step}", operation_id = "step_cheque", tag = "finance", security(("bearer" = [])),
    params(("payment_id" = Uuid, Path), ("step" = ChequeStepDto, Path)),
    request_body = ChequeStepRequest,
    responses(
        (status = 200, body = ChequeDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (cleared or bounced) or NOT_BANKED"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `date`"),
    ))]
pub async fn step_cheque(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, step)): ApiPath<(Uuid, ChequeStepDto)>,
    ApiJson(req): ApiJson<ChequeStepRequest>,
) -> Result<Json<ChequeDto>, ApiError> {
    let step = match step {
        ChequeStepDto::Banked => ChequeStep::Banked,
        ChequeStepDto::Cleared => ChequeStep::Cleared,
    };
    let cheque = statement_matching::cheque_step(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        CustomerPaymentId::from_uuid(id),
        req.expected_version,
        step,
        req.date.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(cheque.into()))
}
