//! Statement runs (finance gaps G2; design F9r). Finance (`finance.manage`) creates a run and
//! marks each statement sent; finance readers read. Statements themselves are the customer
//! statement read; nothing is emailed from here (no email service yet).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::statement_runs::{self, RunInput};
use medina_domain::shared::ids::{BranchId, CustomerId, StatementRunId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::statement_runs::{
    StatementRunDto, StatementRunList, StatementRunRequest, StatementRunStatementsDto,
    StatementRunStatementsQuery, StatementSentRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::routes::finance::iso_date;

/// Creates a statement run: every customer with a balance on the as-of date (only those with
/// something past due when `overdue_only`; only one home branch when given), by name. Requires
/// `finance.manage` and an `Idempotency-Key`; a retry returns the run.
#[utoipa::path(post, path = "/api/v1/finance/statement-runs", operation_id = "create_statement_run", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = StatementRunRequest,
    responses(
        (status = 201, body = StatementRunDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NO_STATEMENTS_DUE, RUN_TOO_LARGE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `as_of`, `period_from`"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<StatementRunRequest>,
) -> Result<(StatusCode, Json<StatementRunDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.statement_runs.create", "", &req)?;
    let date = |field: &str, raw: &Option<String>| {
        raw.as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| iso_date(&ctx, field, t))
            .transpose()
    };
    let input = RunInput {
        branch: req.branch_id.map(BranchId::from_uuid),
        overdue_only: req.overdue_only,
        period_from: date("period_from", &req.period_from)?,
        as_of: date("as_of", &req.as_of)?,
    };
    let run = statement_runs::create_run(&state.directory, &p, ctx.request_id.clone(), key, input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(run.into())))
}

/// Statement runs, newest first (at most 100). Requires a finance reader.
#[utoipa::path(get, path = "/api/v1/finance/statement-runs", operation_id = "list_statement_runs", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = StatementRunList), (status = 403, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<StatementRunList>, ApiError> {
    let runs = statement_runs::list_runs(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(StatementRunList {
        items: runs.into_iter().map(Into::into).collect(),
    }))
}

/// A statement run with its customers, their contacts, balances and whether each was sent.
#[utoipa::path(get, path = "/api/v1/finance/statement-runs/{run_id}", operation_id = "get_statement_run", tag = "finance", security(("bearer" = [])),
    params(("run_id" = Uuid, Path)),
    responses((status = 200, body = StatementRunDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<StatementRunDto>, ApiError> {
    let run = statement_runs::get_run(&state.directory, &p, StatementRunId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

/// A page of the run's statements (50 customers, in the run's order), each for the run's
/// period: what the printed pack shows. Requires a finance reader.
#[utoipa::path(get, path = "/api/v1/finance/statement-runs/{run_id}/statements", operation_id = "statement_run_statements", tag = "finance", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), StatementRunStatementsQuery),
    responses((status = 200, body = StatementRunStatementsDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn statements(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<StatementRunStatementsQuery>,
) -> Result<Json<StatementRunStatementsDto>, ApiError> {
    let page = q.page.unwrap_or(0);
    let (items, total) = statement_runs::run_statements(
        &state.directory,
        &p,
        StatementRunId::from_uuid(id),
        usize::try_from(page).unwrap_or(usize::MAX),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(StatementRunStatementsDto {
        items: items.into_iter().map(Into::into).collect(),
        page,
        page_size: u32::try_from(statement_runs::STATEMENTS_PAGE).unwrap_or(50),
        total: u32::try_from(total).unwrap_or(u32::MAX),
    }))
}

/// Marks a customer's statement in the run sent (email, WhatsApp, print or other). Audited;
/// marking again changes nothing. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/statement-runs/{run_id}/customers/{customer_id}/sent", operation_id = "mark_statement_sent", tag = "finance", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("customer_id" = Uuid, Path)),
    request_body = StatementSentRequest,
    responses(
        (status = 200, body = StatementRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `via`"),
    ))]
pub async fn mark_sent(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((run, customer)): ApiPath<(Uuid, Uuid)>,
    ApiJson(req): ApiJson<StatementSentRequest>,
) -> Result<Json<StatementRunDto>, ApiError> {
    let run = statement_runs::mark_sent(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        StatementRunId::from_uuid(run),
        CustomerId::from_uuid(customer),
        Some(&req.via),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}
