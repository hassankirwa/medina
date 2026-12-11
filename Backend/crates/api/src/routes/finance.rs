//! Finance sub-ledger routes (plan `finance`, phase 2; ADR 0017): journal entries (J1, J2),
//! reversing one, and the accounts and journals the filters offer. Reading needs
//! `finance.read` or `finance.manage`; reversing needs `finance.manage`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::finance;
use medina_application::ports::finance::EntryFilter;
use medina_domain::shared::ids::{BranchId, FinanceAccountId, FinanceEntryId, FinanceJournalId};
use time::{Date, Month};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::finance::{
    EntryDto, EntryPage, EntryQuery, FinanceAccountDto, FinanceJournalDto, ReverseEntryRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// `YYYY-MM-DD`, a real day.
pub(crate) fn iso_date(ctx: &RequestContext, field: &str, raw: &str) -> Result<Date, ApiError> {
    let bad = || ApiError::validation(ctx, field, "must be a date, YYYY-MM-DD");
    let mut parts = raw.split('-');
    let (Some(y), Some(m), Some(d), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad());
    };
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return Err(bad());
    }
    let month = m
        .parse::<u8>()
        .ok()
        .and_then(|m| Month::try_from(m).ok())
        .ok_or_else(bad)?;
    let year = y.parse::<i32>().map_err(|_| bad())?;
    let day = d.parse::<u8>().map_err(|_| bad())?;
    Date::from_calendar_date(year, month, day).map_err(|_| bad())
}

/// `YYYY-MM`, as the first day of that month.
fn period(ctx: &RequestContext, raw: &str) -> Result<Date, ApiError> {
    iso_date(ctx, "period", &format!("{raw}-01"))
        .map_err(|_| ApiError::validation(ctx, "period", "must be a month, YYYY-MM"))
}

/// Journal entries, newest first, filtered by journal, status, month, branch, account or a
/// search on the entry code and customer or supplier names. Requires `finance.read` or
/// `finance.manage`.
#[utoipa::path(get, path = "/api/v1/finance/entries", operation_id = "list_finance_entries", tag = "finance", security(("bearer" = [])),
    params(EntryQuery),
    responses(
        (status = 200, body = EntryPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `period`, `q` or `limit`"),
    ))]
pub async fn list_entries(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<EntryQuery>,
) -> Result<Json<EntryPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = EntryFilter {
        journal: q.journal_id.map(FinanceJournalId::from_uuid),
        status: q.status.map(Into::into),
        month: q.period.as_deref().map(|p| period(&ctx, p)).transpose()?,
        branch: q.branch_id.map(BranchId::from_uuid),
        account: q.account_id.map(FinanceAccountId::from_uuid),
        search: q.q,
    };
    let result = finance::list_entries(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(EntryPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// One posted entry with its lines, each line's matches (undone ones included) and its
/// reversal links. Requires `finance.read` or `finance.manage`.
#[utoipa::path(get, path = "/api/v1/finance/entries/{entry_id}", operation_id = "get_finance_entry", tag = "finance", security(("bearer" = [])),
    params(("entry_id" = Uuid, Path)),
    responses(
        (status = 200, body = EntryDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_entry(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<EntryDto>, ApiError> {
    let entry = finance::get_entry(&state.directory, &p, FinanceEntryId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(entry.into()))
}

/// Reverses a posted entry: posts its mirror on `entry_date` with the reason, once. Its open
/// lines are settled by the reversal's. Requires `finance.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/entries/{entry_id}/reverse", operation_id = "reverse_finance_entry", tag = "finance", security(("bearer" = [])),
    params(("entry_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ReverseEntryRequest,
    responses(
        (status = 201, body = EntryDto, description = "The reversal"),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "ALREADY_REVERSED, MATCHED_PAYMENTS (unmatch them first), INVOICE_HAS_CREDIT_NOTES (cancel or reverse them first), PERIOD_CLOSED, ENTRY_RULES (a reversal is not reversed), USE_WRITE_OFF_REVERSE (a write-off is reversed from the write-off), USE_VAT_RELIEF_REFUSED (VAT relief is reversed by recording the refusal on the claim) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `entry_date` or `reason`"),
    ))]
pub async fn reverse_entry(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ReverseEntryRequest>,
) -> Result<(StatusCode, Json<EntryDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "finance.entry.reverse",
        &id.to_string(),
        &req,
    )?;
    let date = iso_date(&ctx, "entry_date", &req.entry_date)?;
    let reversal = finance::reverse_entry(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        FinanceEntryId::from_uuid(id),
        date,
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(reversal.into())))
}

/// The chart of accounts, by code. Requires `finance.read` or `finance.manage`.
#[utoipa::path(get, path = "/api/v1/finance/accounts", operation_id = "list_finance_accounts", tag = "finance", security(("bearer" = [])),
    responses(
        (status = 200, body = Vec<FinanceAccountDto>),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<FinanceAccountDto>>, ApiError> {
    let rows = finance::list_accounts(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// The journals, by code. Requires `finance.read` or `finance.manage`.
#[utoipa::path(get, path = "/api/v1/finance/journals", operation_id = "list_finance_journals", tag = "finance", security(("bearer" = [])),
    responses(
        (status = 200, body = Vec<FinanceJournalDto>),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_journals(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<FinanceJournalDto>>, ApiError> {
    let rows = finance::list_journals(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}
