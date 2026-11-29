//! Branches and their stock locations.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::organization;
use medina_domain::shared::ids::{BranchId, LocationId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::{BranchDto, BranchKindDto, LocationDto, LocationTypeDto};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, Auth, idempotency_key};

/// Branches visible to the caller: all of them with `organization.branch.manage`,
/// otherwise only branches in the caller's scope. Main warehouse first.
#[utoipa::path(get, path = "/api/v1/branches", operation_id = "list_branches", tag = "organization", security(("bearer" = [])),
    responses((status = 200, body = Vec<BranchDto>), (status = 401, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<BranchDto>>, ApiError> {
    let branches = organization::list_branches(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(branches.into_iter().map(Into::into).collect()))
}

#[utoipa::path(get, path = "/api/v1/branches/{branch_id}", operation_id = "get_branch", tag = "organization", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    responses(
        (status = 200, body = BranchDto),
        (status = 404, body = ErrorBody, description = "Not found, or outside the caller's scope"),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<BranchDto>, ApiError> {
    let branch = organization::get_branch(&state.directory, &p, BranchId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(branch.into()))
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct CreateBranchRequest {
    /// Stable code: A-Z, 0-9, '-' or '_', up to 20 characters. Upper-cased. Cannot change later.
    #[schema(example = "BR-01")]
    pub code: String,
    #[schema(example = "Branch 01")]
    pub name: String,
    /// At most one `main_warehouse` per organization.
    pub kind: BranchKindDto,
    /// IANA zone for business-day boundaries. Defaults to `Africa/Nairobi`.
    pub timezone: Option<String>,
}

/// Create a branch. Requires `organization.branch.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/branches", operation_id = "create_branch", tag = "organization", security(("bearer" = [])),
    request_body = CreateBranchRequest,
    params(("Idempotency-Key" = String, Header, description = "Unique per logical request; retries reuse it")),
    responses(
        (status = 201, body = BranchDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "DUPLICATE_CODE, MAIN_WAREHOUSE_EXISTS or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreateBranchRequest>,
) -> Result<(StatusCode, Json<BranchDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "branches.create", "", &req)?;
    let branch = organization::create_branch_as(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &req.code,
        &req.name,
        req.kind.into(),
        req.timezone.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(branch.into())))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateBranchRequest {
    /// The `version` you last read. A mismatch returns `VERSION_CONFLICT`.
    pub expected_version: i32,
    pub name: Option<String>,
    pub timezone: Option<String>,
    /// Deactivating hides the branch from workspaces; history is kept.
    pub active: Option<bool>,
}

/// Edit branch name, time zone or active flag. Code and kind cannot change.
#[utoipa::path(patch, path = "/api/v1/branches/{branch_id}", operation_id = "update_branch", tag = "organization", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    request_body = UpdateBranchRequest,
    responses(
        (status = 200, body = BranchDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UpdateBranchRequest>,
) -> Result<Json<BranchDto>, ApiError> {
    let branch = organization::update_branch(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        BranchId::from_uuid(id),
        req.expected_version,
        req.name.as_deref(),
        req.timezone.as_deref(),
        req.active,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(branch.into()))
}

#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/locations", tag = "organization", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    responses((status = 200, body = Vec<LocationDto>), (status = 404, body = ErrorBody)))]
pub async fn list_locations(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Vec<LocationDto>>, ApiError> {
    let locations = organization::list_locations(&state.directory, &p, BranchId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(locations.into_iter().map(Into::into).collect()))
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct CreateLocationRequest {
    /// Unique in the organization: A-Z, 0-9, '-', '_' or '.', up to 40 characters.
    #[schema(example = "MAIN.STORE")]
    pub code: String,
    #[schema(example = "Main store room")]
    pub name: String,
    pub location_type: LocationTypeDto,
    /// Optional parent in the same branch (e.g. a bin inside a store).
    pub parent_location_id: Option<Uuid>,
}

/// Create a stock location in a branch. Requires `organization.branch.manage`.
#[utoipa::path(post, path = "/api/v1/branches/{branch_id}/locations", tag = "organization", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = CreateLocationRequest,
    responses(
        (status = 201, body = LocationDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "DUPLICATE_CODE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn create_location(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CreateLocationRequest>,
) -> Result<(StatusCode, Json<LocationDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "locations.create", &id.to_string(), &req)?;
    let location = organization::create_location_as(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BranchId::from_uuid(id),
        req.parent_location_id.map(LocationId::from_uuid),
        &req.code,
        &req.name,
        req.location_type.into(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(location.into())))
}
