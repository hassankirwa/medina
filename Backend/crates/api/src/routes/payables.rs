//! Payables routes (plan `finance` phase 4.4; design P4): supplier ageing and the statement
//! check. Requires `finance.read`.

use axum::Json;
use axum::extract::State;
use medina_application::payables;
use medina_domain::shared::ids::SupplierId;
use time::{OffsetDateTime, UtcOffset};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::payables::{
    SupplierAgeingDto, SupplierAgeingQuery, SupplierStatementCheckDto, SupplierStatementQuery,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiPath, ApiQuery, Auth};
use crate::routes::finance::iso_date;

/// What Medina owes each supplier on Payables, by days past due on `as_of`: not due, 1-30,
/// 31-60, 61-90, over 90; less payments not yet matched. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/payables/ageing", operation_id = "supplier_ageing", tag = "finance", security(("bearer" = [])),
    params(SupplierAgeingQuery),
    responses(
        (status = 200, body = SupplierAgeingDto),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `as_of`"),
    ))]
pub async fn ageing(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<SupplierAgeingQuery>,
) -> Result<Json<SupplierAgeingDto>, ApiError> {
    let as_of = match q.as_of.as_deref() {
        Some(d) => iso_date(&ctx, "as_of", d)?,
        // Kenya keeps East Africa Time all year.
        None => OffsetDateTime::now_utc()
            .to_offset(UtcOffset::from_hms(3, 0, 0).expect("EAT"))
            .date(),
    };
    let rows = payables::ageing(&state.directory, &p, as_of)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(SupplierAgeingDto {
        as_of: as_of.to_string(),
        rows: rows.into_iter().map(Into::into).collect(),
    }))
}

/// A supplier's open items on Payables and, given the balance on their statement, the
/// difference from Medina's. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/payables/suppliers/{supplier_id}/statement-check", operation_id = "supplier_statement_check", tag = "finance", security(("bearer" = [])),
    params(("supplier_id" = Uuid, Path), SupplierStatementQuery),
    responses(
        (status = 200, body = SupplierStatementCheckDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `statement_balance`"),
    ))]
pub async fn statement_check(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(supplier): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<SupplierStatementQuery>,
) -> Result<Json<SupplierStatementCheckDto>, ApiError> {
    let check = payables::statement_check(
        &state.directory,
        &p,
        SupplierId::from_uuid(supplier),
        q.statement_balance.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(check.into()))
}
