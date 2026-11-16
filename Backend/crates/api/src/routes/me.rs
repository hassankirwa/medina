//! The signed-in user's workspace (FR-01).

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use medina_application::identity;
use medina_domain::shared::ids::BranchId;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::{BranchAccessDto, MeResponse};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, Auth};

/// Current user, organization, roles, permissions and accessible branches.
#[utoipa::path(get, path = "/api/v1/me", tag = "me", security(("bearer" = [])),
    responses(
        (status = 200, body = MeResponse),
        (status = 401, body = ErrorBody, description = "Missing, invalid, expired or revoked token"),
        (status = 403, body = ErrorBody, description = "ACCOUNT_NOT_PROVISIONED or ACCOUNT_DISABLED"),
    ))]
pub async fn me(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<MeResponse>, ApiError> {
    let ws = identity::workspace(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ws.into()))
}

/// Active branches the caller can work in, each with the permissions usable there.
#[utoipa::path(get, path = "/api/v1/me/branches", tag = "me", security(("bearer" = [])),
    responses((status = 200, body = Vec<BranchAccessDto>), (status = 401, body = ErrorBody)))]
pub async fn my_branches(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<BranchAccessDto>>, ApiError> {
    let branches = identity::my_branches(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(branches.into_iter().map(Into::into).collect()))
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct SelectWorkingBranchRequest {
    pub branch_id: Uuid,
}

/// Select the working branch. Validated server-side against the caller's branch scope.
#[utoipa::path(put, path = "/api/v1/me/working-branch", tag = "me", security(("bearer" = [])),
    request_body = SelectWorkingBranchRequest,
    responses(
        (status = 200, body = MeResponse),
        (status = 403, body = ErrorBody, description = "Branch not in the caller's scope"),
        (status = 404, body = ErrorBody, description = "No such branch in the caller's organization"),
        (status = 409, body = ErrorBody, description = "INVALID_STATE: branch inactive"),
    ))]
pub async fn select_working_branch(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiJson(req): ApiJson<SelectWorkingBranchRequest>,
) -> Result<Json<MeResponse>, ApiError> {
    let ws = identity::select_working_branch(
        &state.directory,
        &state.directory,
        &p,
        BranchId::from_uuid(req.branch_id),
        ctx.request_id.clone(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(ws.into()))
}

/// Sign out this Keycloak session in Medina: the current token (and any token refreshed
/// from the same session) is rejected from now on. The client must also call Keycloak's
/// end-session endpoint to end the single sign-on session.
#[utoipa::path(post, path = "/api/v1/me/sign-out", tag = "me", security(("bearer" = [])),
    responses((status = 204, description = "Signed out"), (status = 401, body = ErrorBody)))]
pub async fn sign_out(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<StatusCode, ApiError> {
    identity::sign_out(&state.directory, &p, ctx.request_id.clone())
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(StatusCode::NO_CONTENT)
}
