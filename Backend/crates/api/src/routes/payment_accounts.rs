//! Each branch's own M-Pesa till and Gulf account (plan `finance-revision` F1; owner, 24 Dec
//! 2026: set by the branch's head or manager).

use axum::Json;
use axum::extract::State;
use medina_application::payment_accounts::{self, AccountEdit};
use medina_domain::finance::payment_accounts::PaymentAccountKind;
use medina_domain::shared::ids::BranchId;
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::payment_accounts::{
    BranchPaymentAccountChangeDto, BranchPaymentAccountDto, BranchPaymentAccountSettingDto,
    UpdateBranchPaymentAccountRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth};

/// The branches' tills and Gulf accounts the caller may see: finance every branch's, a head
/// or manager the branches they manage (`editable`). Requires `finance.read`, `.manage`,
/// `.approve`, or `finance.payment_accounts.manage` somewhere.
#[utoipa::path(get, path = "/api/v1/settings/branch-payment-accounts", operation_id = "list_branch_payment_accounts", tag = "finance", security(("bearer" = [])),
    responses((status = 200, body = Vec<BranchPaymentAccountSettingDto>), (status = 403, body = ErrorBody)))]
pub async fn list_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<BranchPaymentAccountSettingDto>>, ApiError> {
    let found = payment_accounts::list_for_settings(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(
        found
            .iter()
            .map(|(r, editable)| BranchPaymentAccountSettingDto::of(r, *editable))
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
pub struct AccountPath {
    pub branch_id: Uuid,
    pub kind: String,
}

/// Changes a branch's till or Gulf account: its name, number, start date, or closes it, with
/// a reason. Requires `finance.payment_accounts.manage` at the branch and `expected_version`.
#[utoipa::path(patch, path = "/api/v1/settings/branch-payment-accounts/{branch_id}/{kind}", operation_id = "update_branch_payment_account", tag = "finance", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), ("kind" = String, Path, description = "`mpesa_till` or `gulf_bank`")),
    request_body = UpdateBranchPaymentAccountRequest,
    responses(
        (status = 200, body = BranchPaymentAccountSettingDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or DUPLICATE_ACCOUNT_NUMBER"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming `number`, `label`, `start_date` or `reason`"),
    ))]
pub async fn update_account(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(path): ApiPath<AccountPath>,
    ApiJson(req): ApiJson<UpdateBranchPaymentAccountRequest>,
) -> Result<Json<BranchPaymentAccountSettingDto>, ApiError> {
    let kind: PaymentAccountKind = path
        .kind
        .parse()
        .map_err(|_| ctx.err(medina_application::AppError::NotFound("payment account")))?;
    let record = payment_accounts::update_branch_account(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        BranchId::from_uuid(path.branch_id),
        kind,
        &AccountEdit {
            label: req.label,
            number: req.number,
            active: req.active,
            start_date: req.start_date,
            expected_version: req.expected_version,
            reason: Some(req.reason),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(BranchPaymentAccountSettingDto::of(&record, true)))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HistoryQuery {
    /// One branch's changes only.
    pub branch_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<i64>,
}

/// Changes to the branches' accounts, newest first. Same permissions as the list.
#[utoipa::path(get, path = "/api/v1/settings/branch-payment-accounts/history", operation_id = "list_branch_payment_account_history", tag = "finance", security(("bearer" = [])),
    params(HistoryQuery),
    responses((status = 200, body = Vec<BranchPaymentAccountChangeDto>), (status = 403, body = ErrorBody)))]
pub async fn history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<Vec<BranchPaymentAccountChangeDto>>, ApiError> {
    let found = payment_accounts::history(
        &state.directory,
        &p,
        q.branch_id.map(BranchId::from_uuid),
        q.limit.unwrap_or(50),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BranchAccountsQuery {
    pub branch_id: Uuid,
}

/// A branch's own M-Pesa till and Gulf account, as staff at its counter see them. Requires
/// `finance.counter` or `finance.payment_accounts.manage` at the branch, or `finance.read`,
/// `.manage` or `.approve`.
#[utoipa::path(get, path = "/api/v1/finance/payment-accounts", operation_id = "list_counter_payment_accounts", tag = "finance", security(("bearer" = [])),
    params(BranchAccountsQuery),
    responses((status = 200, body = Vec<BranchPaymentAccountDto>), (status = 403, body = ErrorBody)))]
pub async fn branch_accounts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<BranchAccountsQuery>,
) -> Result<Json<Vec<BranchPaymentAccountDto>>, ApiError> {
    let accounts =
        payment_accounts::branch_accounts(&state.directory, &p, BranchId::from_uuid(q.branch_id))
            .await
            .map_err(|e| ctx.err(e))?;
    Ok(Json(accounts.iter().map(Into::into).collect()))
}
