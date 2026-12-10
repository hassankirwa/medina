//! Receivables routes (plan `finance` phase 5.4; designs F9, F9a, F10): customer statements
//! and receivables ageing from posted entries. Requires `finance.read`.

use axum::Json;
use axum::extract::State;
use medina_application::receivables;
use medina_domain::shared::ids::{BranchId, CustomerId};
use time::{Date, Month, OffsetDateTime, UtcOffset};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::receivables::{
    CustomerStatementDto, ReceivablesAgeingDto, ReceivablesAgeingQuery, StatementQuery,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiPath, ApiQuery, Auth};
use crate::routes::finance::iso_date;

/// Today in Kenya, which keeps East Africa Time all year.
fn today() -> Date {
    OffsetDateTime::now_utc()
        .to_offset(UtcOffset::from_hms(3, 0, 0).expect("EAT"))
        .date()
}

/// The first day of the month before `day`'s.
fn first_of_last_month(day: Date) -> Date {
    let (year, month) = match day.month() {
        Month::January => (day.year() - 1, Month::December),
        m => (day.year(), m.previous()),
    };
    Date::from_calendar_date(year, month, 1).expect("first of the month")
}

/// What each customer owes on Receivables, by days past due on `as_of`: not due, 1-30, 31-60,
/// 61-90, over 90; less payments not yet matched. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/receivables/ageing", operation_id = "receivables_ageing", tag = "finance", security(("bearer" = [])),
    params(ReceivablesAgeingQuery),
    responses(
        (status = 200, body = ReceivablesAgeingDto),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `as_of`"),
    ))]
pub async fn ageing(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ReceivablesAgeingQuery>,
) -> Result<Json<ReceivablesAgeingDto>, ApiError> {
    let as_of = match q.as_of.as_deref() {
        Some(d) => iso_date(&ctx, "as_of", d)?,
        None => today(),
    };
    let rows = receivables::ageing(
        &state.directory,
        &p,
        as_of,
        q.branch_id.map(BranchId::from_uuid),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(ReceivablesAgeingDto {
        as_of: as_of.to_string(),
        rows: rows.into_iter().map(Into::into).collect(),
    }))
}

/// A customer's statement: posted lines on Receivables from `from` to `to` with a running
/// balance, the balance brought forward and the closing one; what is open by age on `to`; the
/// open invoices and the payments not yet matched. At most a year. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/receivables/customers/{customer_id}/statement", operation_id = "customer_statement", tag = "finance", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), StatementQuery),
    responses(
        (status = 200, body = CustomerStatementDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `from`, `to`"),
    ))]
pub async fn statement(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(customer): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<StatementQuery>,
) -> Result<Json<CustomerStatementDto>, ApiError> {
    let to = match q.to.as_deref() {
        Some(d) => iso_date(&ctx, "to", d)?,
        None => today(),
    };
    let from = match q.from.as_deref() {
        Some(d) => iso_date(&ctx, "from", d)?,
        None => first_of_last_month(to),
    };
    let statement = receivables::statement(
        &state.directory,
        &p,
        CustomerId::from_uuid(customer),
        from,
        to,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(statement.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn the_default_period_starts_last_month() {
        assert_eq!(
            first_of_last_month(date!(2026 - 12 - 10)),
            date!(2026 - 11 - 01)
        );
        assert_eq!(
            first_of_last_month(date!(2027 - 01 - 05)),
            date!(2026 - 12 - 01)
        );
    }
}
