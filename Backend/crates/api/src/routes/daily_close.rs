//! Daily closing, reconciliation and money moved between Medina's own accounts (plan
//! `finance-revision` section 7, F5; ADR 0023).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::daily_close::{self, NotesInput};
use medina_application::money_transfers::{self, TransferInput};
use medina_domain::shared::ids::{BranchId, FinanceJournalId, StatementLineId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::daily_close::{
    BankCashRequest, BranchDayDto, BranchDayQuery, BranchDayViewDto, CancelMoneyTransferRequest,
    CloseBranchDayRequest, CountCashRequest, DailyReconciliationDto, ExplainItemRequest,
    MatchTransferLineRequest, MoneyTransferDto, MoneyTransferRequest, MoneyTransfersQuery,
    NoteBranchDayRequest, RecentDaysQuery, ReconciliationQuery, ReopenBranchDayRequest,
    StatementBalanceDto, StatementBalanceRequest, StatementBalancesQuery,
    UnmatchTransferLineRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// A branch's day: its count, the till and Gulf compared, and what stops it closing. The cash
/// expected is not shown until it is counted. Requires `finance.counter` or
/// `finance.till.close` at the branch, or `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/branch-days/day", operation_id = "get_branch_day", tag = "finance", security(("bearer" = [])),
    params(BranchDayQuery),
    responses((status = 200, body = BranchDayViewDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn day(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<BranchDayQuery>,
) -> Result<Json<BranchDayViewDto>, ApiError> {
    let found = daily_close::view_day(
        &state.directory,
        &p,
        BranchId::from_uuid(q.branch_id),
        q.day.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into()))
}

/// The latest counted and closed days, newest first: finance every branch, a branch its own.
#[utoipa::path(get, path = "/api/v1/finance/branch-days", operation_id = "list_branch_days", tag = "finance", security(("bearer" = [])),
    params(RecentDaysQuery),
    responses((status = 200, body = Vec<BranchDayDto>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn days(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<RecentDaysQuery>,
) -> Result<Json<Vec<BranchDayDto>>, ApiError> {
    let found =
        daily_close::recent_days(&state.directory, &p, q.branch_id.map(BranchId::from_uuid))
            .await
            .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

/// Keeps what was counted in the till, then compares it. Counting again needs a reason; every
/// count is kept. Requires `finance.counter` or `finance.till.close` at the branch.
#[utoipa::path(post, path = "/api/v1/finance/branch-days", operation_id = "count_branch_cash", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CountCashRequest,
    responses(
        (status = 201, body = BranchDayDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "DAY_CLOSED"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn count(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CountCashRequest>,
) -> Result<(StatusCode, Json<BranchDayDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.branch_day.count", "", &req)?;
    let done = daily_close::count_cash(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BranchId::from_uuid(req.branch_id),
        req.day.as_deref(),
        &req.counted,
        req.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(done.into())))
}

/// The reason for a cash difference, the total the till's phone shows, and explanations.
#[utoipa::path(post, path = "/api/v1/finance/branch-days/{id}/notes", operation_id = "note_branch_day", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = NoteBranchDayRequest,
    responses(
        (status = 200, body = BranchDayDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, or the day is not counted"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn note(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<NoteBranchDayRequest>,
) -> Result<Json<BranchDayDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.branch_day.note",
        &id.to_string(),
        &req,
    )?;
    let done = daily_close::note_day(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        &NotesInput {
            difference_reason: req.difference_reason,
            till_stated: req.till_stated,
            till_explanation: req.till_explanation,
            gulf_explanation: req.gulf_explanation,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(done.into()))
}

/// Closes the day and approves its cash difference, which is posted to Cash differences. After
/// it no cash entry is dated on or before the day. Requires `finance.till.close` at the
/// branch, or `finance.approve`; never whoever counted, when there is a difference.
#[utoipa::path(post, path = "/api/v1/finance/branch-days/{id}/close", operation_id = "close_branch_day", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CloseBranchDayRequest,
    responses(
        (status = 200, body = BranchDayDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "NOT_COUNTED, EARLIER_DAY_OPEN, CASH_MOVED, DIFFERENCE_REASON, SAME_PERSON, TILL_DIFFERS, TILL_NOT_COMPARED, GULF_DIFFERS, PERIOD_CLOSED or VERSION_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn close(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CloseBranchDayRequest>,
) -> Result<Json<BranchDayDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.branch_day.close",
        &id.to_string(),
        &req,
    )?;
    let done = daily_close::close_day(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(done.into()))
}

/// Reopens the branch's latest closed day with a reason: its difference is reversed and the
/// cash counted again. Requires `finance.till.close` at the branch, or `finance.approve`.
#[utoipa::path(post, path = "/api/v1/finance/branch-days/{id}/reopen", operation_id = "reopen_branch_day", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReopenBranchDayRequest,
    responses(
        (status = 200, body = BranchDayDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "LATER_DAY_CLOSED, PERIOD_CLOSED or VERSION_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn reopen(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ReopenBranchDayRequest>,
) -> Result<Json<BranchDayDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.branch_day.reopen",
        &id.to_string(),
        &req,
    )?;
    let done = daily_close::reopen_day(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        Some(&req.reason),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(done.into()))
}

/// Every branch's day on one page, and what still needs a person up to it. Requires
/// `finance.read`, `.manage` or `.approve`.
#[utoipa::path(get, path = "/api/v1/finance/reconciliation", operation_id = "get_daily_reconciliation", tag = "finance", security(("bearer" = [])),
    params(ReconciliationQuery),
    responses((status = 200, body = DailyReconciliationDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn reconciliation(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ReconciliationQuery>,
) -> Result<Json<DailyReconciliationDto>, ApiError> {
    let found = daily_close::reconciliation(&state.directory, &p, q.day.as_deref())
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into()))
}

/// Explains an open item, once. It stays listed with its explanation. Requires
/// `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/reconciliation/explanations", operation_id = "explain_reconciliation_item", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = ExplainItemRequest,
    responses(
        (status = 204),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "ALREADY_EXPLAINED or MATCH_INSTEAD"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn explain(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<ExplainItemRequest>,
) -> Result<StatusCode, ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.reconciliation.explain", "", &req)?;
    daily_close::explain(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &req.kind,
        req.object_id,
        Some(&req.reason),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Each branch till and Gulf account that moved in a month: the ledger's balance at its end
/// and the statement's. Requires `finance.read`, `.manage` or `.approve`.
#[utoipa::path(get, path = "/api/v1/finance/statement-balances", operation_id = "list_statement_balances", tag = "finance", security(("bearer" = [])),
    params(StatementBalancesQuery),
    responses((status = 200, body = Vec<StatementBalanceDto>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn balances(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<StatementBalancesQuery>,
) -> Result<Json<Vec<StatementBalanceDto>>, ApiError> {
    let found = daily_close::statement_balances(&state.directory, &p, &q.month)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

/// Records a statement's closing balance for a month; a difference from the ledger needs an
/// explanation. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/statement-balances", operation_id = "record_statement_balance", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = StatementBalanceRequest,
    responses(
        (status = 200, body = StatementBalanceDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn record_balance(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<StatementBalanceRequest>,
) -> Result<Json<StatementBalanceDto>, ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.statement_balance.record", "", &req)?;
    let done = daily_close::record_statement_balance(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        FinanceJournalId::from_uuid(req.journal_id),
        &req.month,
        &req.closing_balance,
        req.explanation.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(done.into()))
}

/// Cash banked and money moved between accounts, newest first (at most 200): finance every
/// one, a branch its own.
#[utoipa::path(get, path = "/api/v1/finance/money-transfers", operation_id = "list_money_transfers", tag = "finance", security(("bearer" = [])),
    params(MoneyTransfersQuery),
    responses((status = 200, body = Vec<MoneyTransferDto>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 422, body = ErrorBody)))]
pub async fn transfers(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<MoneyTransfersQuery>,
) -> Result<Json<Vec<MoneyTransferDto>>, ApiError> {
    let found = money_transfers::list(
        &state.directory,
        &p,
        q.branch_id.map(BranchId::from_uuid),
        q.open,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

/// Cash taken from the branch's till to its Gulf account, with the deposit slip's number. It is
/// in transit until the statement shows it. Requires `finance.counter` or
/// `finance.till.close` at the branch.
#[utoipa::path(post, path = "/api/v1/finance/bankings", operation_id = "bank_cash", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = BankCashRequest,
    responses(
        (status = 201, body = MoneyTransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "SLIP_USED, DAY_CLOSED, PERIOD_CLOSED or NO_BRANCH_ACCOUNT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn bank_cash(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<BankCashRequest>,
) -> Result<(StatusCode, Json<MoneyTransferDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.banking.record", "", &req)?;
    let done = money_transfers::bank_cash(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BranchId::from_uuid(req.branch_id),
        &req.amount,
        Some(&req.reference),
        req.day.as_deref(),
        req.note.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(done.into())))
}

/// Money moved from a branch's till or bank account to another of Medina's accounts: never a
/// sale or a customer's payment. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/money-transfers", operation_id = "record_money_transfer", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = MoneyTransferRequest,
    responses(
        (status = 201, body = MoneyTransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PERIOD_CLOSED"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn transfer(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<MoneyTransferRequest>,
) -> Result<(StatusCode, Json<MoneyTransferDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.money_transfer.record", "", &req)?;
    let done = money_transfers::transfer(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        FinanceJournalId::from_uuid(req.from_journal_id),
        FinanceJournalId::from_uuid(req.to_journal_id),
        &TransferInput {
            amount: req.amount,
            charge: req.charge,
            day: req.day,
            reference: req.reference,
            note: req.note,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(done.into())))
}

/// Confirms that a statement line is one side of the transfer; an arrival is posted on the
/// line's date. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/money-transfers/{id}/match", operation_id = "match_money_transfer_line", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = MatchTransferLineRequest,
    responses(
        (status = 200, body = MoneyTransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "LINE_DOES_NOT_FIT, PERIOD_CLOSED or VERSION_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn match_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<MatchTransferLineRequest>,
) -> Result<Json<MoneyTransferDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.money_transfer.match",
        &id.to_string(),
        &req,
    )?;
    let done = money_transfers::match_line(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        StatementLineId::from_uuid(req.line_id),
        req.line_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(done.into()))
}

/// Undoes a wrong match with a reason: the line is open again. Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/money-transfers/{id}/unmatch", operation_id = "unmatch_money_transfer_line", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = UnmatchTransferLineRequest,
    responses(
        (status = 200, body = MoneyTransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn unmatch_line(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UnmatchTransferLineRequest>,
) -> Result<Json<MoneyTransferDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.money_transfer.unmatch",
        &id.to_string(),
        &req,
    )?;
    let done = money_transfers::unmatch_line(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        StatementLineId::from_uuid(req.line_id),
        Some(&req.reason),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(done.into()))
}

/// Cancels a transfer no statement shows yet: the money is back where it was. Requires
/// `finance.manage`, or `finance.till.close` for the branch's own banking.
#[utoipa::path(post, path = "/api/v1/finance/money-transfers/{id}/cancel", operation_id = "cancel_money_transfer", tag = "finance", security(("bearer" = [])),
    params(("id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CancelMoneyTransferRequest,
    responses(
        (status = 200, body = MoneyTransferDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, DAY_CLOSED, or a statement shows it"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn cancel(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CancelMoneyTransferRequest>,
) -> Result<Json<MoneyTransferDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.money_transfer.cancel",
        &id.to_string(),
        &req,
    )?;
    let done = money_transfers::cancel(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        Some(&req.reason),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(done.into()))
}
