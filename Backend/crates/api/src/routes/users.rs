//! Roles and user administration.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::identity::members::{self, AccessInput};
use medina_application::login_emails;
use medina_application::ports::login_emails::LoginEmailStore;
use medina_application::ports::store::MembershipStatus;
use medina_domain::shared::ids::{BranchId, UserId};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::{MemberDto, MemberPage, RoleDto};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// System roles and the permissions each grants. Requires `identity.user.read`.
#[utoipa::path(get, path = "/api/v1/roles", tag = "users", security(("bearer" = [])),
    responses((status = 200, body = Vec<RoleDto>), (status = 403, body = ErrorBody)))]
pub async fn roles(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<RoleDto>>, ApiError> {
    let roles = members::list_roles(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(roles.into_iter().map(Into::into).collect()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// Members of the caller's organization. Requires `identity.user.read`.
#[utoipa::path(get, path = "/api/v1/users", operation_id = "list_users", tag = "users", security(("bearer" = [])),
    params(PageQuery),
    responses((status = 200, body = MemberPage), (status = 403, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PageQuery>,
) -> Result<Json<MemberPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = members::list_members(&state.directory, &p, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(MemberPage {
        items: result.items.into_iter().map(Into::into).collect(),
        login_emails_enabled: state.directory.login_emails_enabled(),
        next_cursor: result.next_cursor,
    }))
}

#[utoipa::path(get, path = "/api/v1/users/{user_id}", operation_id = "get_user", tag = "users", security(("bearer" = [])),
    params(("user_id" = Uuid, Path)),
    responses((status = 200, body = MemberDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<MemberDto>, ApiError> {
    let member = members::get_member(&state.directory, &p, UserId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(member.into()))
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct InviteUserRequest {
    /// Must match the email on the person's Keycloak account, and be verified there.
    #[schema(example = "agent@example.test")]
    pub email: String,
    pub display_name: String,
    #[schema(example = json!(["telesales_agent"]))]
    pub roles: Vec<String>,
    /// Grant every branch, including future ones. Exclusive with `branch_ids`.
    #[serde(default)]
    pub all_branches: bool,
    #[serde(default)]
    pub branch_ids: Vec<Uuid>,
}

/// Invite a user by email with roles and branch scope. They gain access at their first
/// Keycloak sign-in with that verified email. Where login emails are set up, they are emailed a
/// link to choose a password. Requires `identity.user.manage`.
#[utoipa::path(post, path = "/api/v1/users", tag = "users", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = InviteUserRequest,
    responses(
        (status = 201, body = MemberDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "ALREADY_MEMBER or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "Invalid email, unknown role or branch"),
    ))]
pub async fn invite(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<InviteUserRequest>,
) -> Result<(StatusCode, Json<MemberDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "users.invite", "", &req)?;
    let access = AccessInput {
        roles: req.roles,
        all_branches: req.all_branches,
        branch_ids: req
            .branch_ids
            .into_iter()
            .map(BranchId::from_uuid)
            .collect(),
    };
    let member = members::invite_member_as(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &req.email,
        &req.display_name,
        &access,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(member.into())))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SetAccessRequest {
    pub expected_version: i32,
    pub roles: Vec<String>,
    #[serde(default)]
    pub all_branches: bool,
    #[serde(default)]
    pub branch_ids: Vec<Uuid>,
}

/// Replace a member's roles and branch scope. You cannot change your own access, and the
/// organization must keep at least one active user administrator.
#[utoipa::path(put, path = "/api/v1/users/{user_id}/access", tag = "users", security(("bearer" = [])),
    params(("user_id" = Uuid, Path)),
    request_body = SetAccessRequest,
    responses(
        (status = 200, body = MemberDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE (last administrator)"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn set_access(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<SetAccessRequest>,
) -> Result<Json<MemberDto>, ApiError> {
    let access = AccessInput {
        roles: req.roles,
        all_branches: req.all_branches,
        branch_ids: req
            .branch_ids
            .into_iter()
            .map(BranchId::from_uuid)
            .collect(),
    };
    let member = members::set_member_access(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        UserId::from_uuid(id),
        req.expected_version,
        &access,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(member.into()))
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct StatusChangeRequest {
    pub expected_version: i32,
    /// Recorded on the audit event.
    pub reason: Option<String>,
}

async fn change_status(
    state: &AppState,
    ctx: &RequestContext,
    p: &medina_application::identity::Principal,
    headers: &HeaderMap,
    id: Uuid,
    req: &StatusChangeRequest,
    status: MembershipStatus,
) -> Result<Json<MemberDto>, ApiError> {
    let operation = match status {
        MembershipStatus::Suspended => "users.suspend",
        MembershipStatus::Active => "users.reactivate",
    };
    let key = idempotency_key(headers, ctx, operation, &id.to_string(), req)?;
    let member = members::set_membership_status(
        &state.directory,
        p,
        ctx.request_id.clone(),
        key,
        UserId::from_uuid(id),
        req.expected_version,
        status,
        req.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(member.into()))
}

/// Suspend a membership: the user can no longer act in this organization. Takes effect on
/// their next request.
#[utoipa::path(post, path = "/api/v1/users/{user_id}/suspend", tag = "users", security(("bearer" = [])),
    params(("user_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = StatusChangeRequest,
    responses(
        (status = 200, body = MemberDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
    ))]
pub async fn suspend(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<StatusChangeRequest>,
) -> Result<Json<MemberDto>, ApiError> {
    change_status(
        &state,
        &ctx,
        &p,
        &headers,
        id,
        &req,
        MembershipStatus::Suspended,
    )
    .await
}

#[utoipa::path(post, path = "/api/v1/users/{user_id}/reactivate", tag = "users", security(("bearer" = [])),
    params(("user_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = StatusChangeRequest,
    responses(
        (status = 200, body = MemberDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
    ))]
pub async fn reactivate(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<StatusChangeRequest>,
) -> Result<Json<MemberDto>, ApiError> {
    change_status(
        &state,
        &ctx,
        &p,
        &headers,
        id,
        &req,
        MembershipStatus::Active,
    )
    .await
}

/// Email a member a link to choose their own password: the invitation again if they have not
/// signed in yet, otherwise a password reset. Sent in the background; `login_email` on the
/// member says how it went. Requires `identity.user.manage`.
#[utoipa::path(post, path = "/api/v1/users/{user_id}/login-email", operation_id = "send_login_email", tag = "users", security(("bearer" = [])),
    params(("user_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    responses(
        (status = 202, body = MemberDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (suspended, disabled, or an email is already on its way) or LOGIN_EMAIL_NOT_SET_UP"),
    ))]
pub async fn send_login_email(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<(StatusCode, Json<MemberDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "users.login_email", &id.to_string(), &())?;
    let member = login_emails::request(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        UserId::from_uuid(id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::ACCEPTED, Json(member.into())))
}

#[derive(Debug, Default, Deserialize, Serialize, ToSchema)]
pub struct RevokeSessionsRequest {
    pub reason: Option<String>,
}

/// Reject every access token issued to this user up to now. Requires
/// `identity.session.revoke`. Also end their sessions in Keycloak to stop new sign-ins.
#[utoipa::path(post, path = "/api/v1/users/{user_id}/revoke-sessions", tag = "users", security(("bearer" = [])),
    params(("user_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = RevokeSessionsRequest,
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn revoke_sessions(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<RevokeSessionsRequest>,
) -> Result<StatusCode, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "users.revoke_sessions",
        &id.to_string(),
        &req,
    )?;
    members::revoke_sessions(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        UserId::from_uuid(id),
        req.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(StatusCode::NO_CONTENT)
}
