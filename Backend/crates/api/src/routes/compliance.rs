//! Compliance and codes routes (warehouse plan section 9). Reading: `compliance.read`.
//! Changing settings, site details, flags, labels and going live: `compliance.manage`.
//! The demo status and barcode parsing: any member. Edits take `expected_version`; label
//! issue and go-live commands take an `Idempotency-Key`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::compliance;
use medina_application::context::Page;
use medina_application::ports::compliance::{GoLiveStep, HistoryFilter, LabelFilter};
use medina_domain::shared::ids::BranchId;
use serde::Deserialize;
use time::OffsetDateTime;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::compliance::{
    ComplianceHistoryPage, ComplianceSettingsDto, ComplianceStatusDto, GoLiveChecklistDto,
    GoLiveRequestBody, GoLiveRequestDto, GoLiveStepDto, GoLiveStepRequest, IssueLabelRequest,
    IssuedLabelDto, IssuedLabelPage, ParseBarcodeRequest, ParsedBarcodeDto, SetFeatureRequest,
    SiteComplianceDto, UpdateComplianceSettingsRequest, UpdateSiteComplianceRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

fn pairs(map: &std::collections::BTreeMap<String, String>) -> Vec<(String, String)> {
    map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Demo or live, and the watermark to show while in demo. Any member.
#[utoipa::path(get, path = "/api/v1/compliance/status", operation_id = "get_compliance_status", tag = "compliance", security(("bearer" = [])),
    responses((status = 200, body = ComplianceStatusDto)))]
pub async fn status(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<ComplianceStatusDto>, ApiError> {
    let s = compliance::status(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(s.into()))
}

/// The organization's compliance and code settings. Requires `compliance.read`.
#[utoipa::path(get, path = "/api/v1/compliance/settings", operation_id = "get_compliance_settings", tag = "compliance", security(("bearer" = [])),
    responses((status = 200, body = ComplianceSettingsDto), (status = 403, body = ErrorBody)))]
pub async fn get_settings(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<ComplianceSettingsDto>, ApiError> {
    let r = compliance::get_settings(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Changes settings by key, each recorded in the history with the reason. Demo mode refuses
/// PPB reporting and production eTIMS. Requires `compliance.manage`.
#[utoipa::path(patch, path = "/api/v1/compliance/settings", operation_id = "update_compliance_settings", tag = "compliance", security(("bearer" = [])),
    request_body = UpdateComplianceSettingsRequest,
    responses(
        (status = 200, body = ComplianceSettingsDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `changes.<key>`, `reason`"),
    ))]
pub async fn update_settings(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiJson(req): ApiJson<UpdateComplianceSettingsRequest>,
) -> Result<Json<ComplianceSettingsDto>, ApiError> {
    let r = compliance::update_settings(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        req.expected_version,
        &pairs(&req.changes),
        req.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(r.into()))
}

/// Every branch with its codes, licences and feature flags. Requires `compliance.read`.
#[utoipa::path(get, path = "/api/v1/compliance/sites", operation_id = "list_compliance_sites", tag = "compliance", security(("bearer" = [])),
    responses((status = 200, body = Vec<SiteComplianceDto>), (status = 403, body = ErrorBody)))]
pub async fn list_sites(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<Vec<SiteComplianceDto>>, ApiError> {
    let sites = compliance::list_sites(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(sites.into_iter().map(Into::into).collect()))
}

/// One branch's codes, licences and flags. Requires `compliance.read`.
#[utoipa::path(get, path = "/api/v1/compliance/sites/{branch_id}", operation_id = "get_compliance_site", tag = "compliance", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    responses((status = 200, body = SiteComplianceDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_site(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<SiteComplianceDto>, ApiError> {
    let s = compliance::get_site(&state.directory, &p, BranchId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(s.into()))
}

/// Changes a branch's codes and licences by key (`site.gln`…). A GLN needs 13 digits and a
/// valid check digit; no two sites share a GLN, eTIMS ID or site code; a branch that sells
/// needs an eTIMS ID. Requires `compliance.manage`.
#[utoipa::path(patch, path = "/api/v1/compliance/sites/{branch_id}", operation_id = "update_compliance_site", tag = "compliance", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    request_body = UpdateSiteComplianceRequest,
    responses(
        (status = 200, body = SiteComplianceDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, DUPLICATE_GLN, DUPLICATE_ETIMS_ID or DUPLICATE_SITE_CODE"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `changes.<key>`, `reason`"),
    ))]
pub async fn update_site(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UpdateSiteComplianceRequest>,
) -> Result<Json<SiteComplianceDto>, ApiError> {
    let s = compliance::save_site(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        BranchId::from_uuid(id),
        req.expected_version,
        &pairs(&req.changes),
        req.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(s.into()))
}

/// Switches one warehouse-plan feature on or off at a branch. Requires `compliance.manage`.
#[utoipa::path(put, path = "/api/v1/compliance/sites/{branch_id}/features/{flag}", operation_id = "set_compliance_feature", tag = "compliance", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), ("flag" = String, Path, description = "bins, scanning, receiving_qa, putaway, pick_pack, dispatch, returns_recalls or temperature")),
    request_body = SetFeatureRequest,
    responses(
        (status = 200, body = SiteComplianceDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `flag`, `reason`"),
    ))]
pub async fn set_feature(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, flag)): ApiPath<(Uuid, String)>,
    ApiJson(req): ApiJson<SetFeatureRequest>,
) -> Result<Json<SiteComplianceDto>, ApiError> {
    let s = compliance::set_feature(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        BranchId::from_uuid(id),
        &flag,
        req.enabled,
        req.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(s.into()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HistoryQuery {
    pub branch_id: Option<Uuid>,
    /// Exact key, such as `site.gln` or `gs1.company_prefix`.
    pub setting: Option<String>,
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// Every change to settings, site details and flags, newest first. Requires `compliance.read`.
#[utoipa::path(get, path = "/api/v1/compliance/history", operation_id = "list_compliance_history", tag = "compliance", security(("bearer" = [])),
    params(HistoryQuery),
    responses((status = 200, body = ComplianceHistoryPage), (status = 403, body = ErrorBody)))]
pub async fn history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<ComplianceHistoryPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = HistoryFilter {
        branch_id: q.branch_id.map(BranchId::from_uuid),
        setting: q.setting,
    };
    let r = compliance::history(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ComplianceHistoryPage {
        items: r.items.into_iter().map(Into::into).collect(),
        next_cursor: r.next_cursor,
    }))
}

/// Issues a ship-to label, a zone sign or an SSCC from the codes in force; it keeps them
/// whatever changes later. An SSCC takes the next serial. Requires `compliance.manage`.
#[utoipa::path(post, path = "/api/v1/compliance/labels", operation_id = "issue_compliance_label", tag = "compliance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = IssueLabelRequest,
    responses(
        (status = 201, body = IssuedLabelDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `kind`, `zone`, `branch_id` (no GLN or details yet)"),
    ))]
pub async fn issue_label(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<IssueLabelRequest>,
) -> Result<(StatusCode, Json<IssuedLabelDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "compliance.label.issue", "", &req)?;
    let l = compliance::issue_label(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BranchId::from_uuid(req.branch_id),
        &req.kind,
        req.zone.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(l.into())))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LabelQuery {
    pub branch_id: Option<Uuid>,
    /// Only labels issued in demo mode (the reprint list after go-live).
    pub demo_only: Option<bool>,
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// Issued labels, newest first. Requires `compliance.read`.
#[utoipa::path(get, path = "/api/v1/compliance/labels", operation_id = "list_compliance_labels", tag = "compliance", security(("bearer" = [])),
    params(LabelQuery),
    responses((status = 200, body = IssuedLabelPage), (status = 403, body = ErrorBody)))]
pub async fn list_labels(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<LabelQuery>,
) -> Result<Json<IssuedLabelPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = LabelFilter {
        branch_id: q.branch_id.map(BranchId::from_uuid),
        demo_only: q.demo_only.unwrap_or(false),
    };
    let r = compliance::list_labels(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(IssuedLabelPage {
        items: r.items.into_iter().map(Into::into).collect(),
        next_cursor: r.next_cursor,
    }))
}

/// One issued label, exactly as issued. Requires `compliance.read`.
#[utoipa::path(get, path = "/api/v1/compliance/labels/{label_id}", operation_id = "get_compliance_label", tag = "compliance", security(("bearer" = [])),
    params(("label_id" = Uuid, Path)),
    responses((status = 200, body = IssuedLabelDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_label(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<IssuedLabelDto>, ApiError> {
    let l = compliance::get_label(&state.directory, &p, id)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(l.into()))
}

/// The go-live checklist and any open request. Requires `compliance.read`.
#[utoipa::path(get, path = "/api/v1/compliance/go-live", operation_id = "get_go_live_checklist", tag = "compliance", security(("bearer" = [])),
    responses((status = 200, body = GoLiveChecklistDto), (status = 403, body = ErrorBody)))]
pub async fn go_live_checklist(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<Json<GoLiveChecklistDto>, ApiError> {
    let c = compliance::go_live_checklist(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(c.into()))
}

/// Asks to go live. Refused while any checklist item fails: a 952 prefix or GLN, a `DEMO`
/// code, a site without GLN or licence, a selling site without eTIMS ID, an unconfirmed
/// layout. Another admin decides. Requires `compliance.manage`.
#[utoipa::path(post, path = "/api/v1/compliance/go-live", operation_id = "request_go_live", tag = "compliance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = GoLiveRequestBody,
    responses(
        (status = 201, body = GoLiveRequestDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "GO_LIVE_BLOCKED, GO_LIVE_PENDING, INVALID_STATE (already live) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`"),
    ))]
pub async fn request_go_live(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<GoLiveRequestBody>,
) -> Result<(StatusCode, Json<GoLiveRequestDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "compliance.go_live.request", "", &req)?;
    let g = compliance::request_go_live(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        req.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(g.into())))
}

/// Approves (another admin, never the requester: the checklist runs again and the mode
/// becomes live), rejects (with a comment), or withdraws (the requester). Requires
/// `compliance.manage`.
#[utoipa::path(post, path = "/api/v1/compliance/go-live/{request_id}/{step}", operation_id = "step_go_live", tag = "compliance", security(("bearer" = [])),
    params(("request_id" = Uuid, Path), ("step" = GoLiveStepDto, Path), ("Idempotency-Key" = String, Header)),
    request_body = GoLiveStepRequest,
    responses(
        (status = 200, body = GoLiveRequestDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, GO_LIVE_BLOCKED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `comment`"),
    ))]
pub async fn step_go_live(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, GoLiveStepDto)>,
    ApiJson(req): ApiJson<GoLiveStepRequest>,
) -> Result<Json<GoLiveRequestDto>, ApiError> {
    let operation = format!(
        "compliance.go_live.{}",
        serde_json::json!(step).as_str().unwrap_or("step")
    );
    let key = idempotency_key(&headers, &ctx, &operation, &id.to_string(), &req)?;
    let step = match step {
        GoLiveStepDto::Approve => GoLiveStep::Approve,
        GoLiveStepDto::Reject => GoLiveStep::Reject,
        GoLiveStepDto::Withdraw => GoLiveStep::Withdraw,
    };
    let g = compliance::decide_go_live(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        id,
        req.expected_version,
        step,
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(g.into()))
}

/// Reads a scan or a typed GS1 string through the one GS1 module: each field, with dates
/// resolved. A wrong check digit is `GS1_INVALID` with the expected digit. Any member.
#[utoipa::path(post, path = "/api/v1/gs1/parse", operation_id = "parse_gs1", tag = "compliance", security(("bearer" = [])),
    request_body = ParseBarcodeRequest,
    responses(
        (status = 200, body = ParsedBarcodeDto),
        (status = 422, body = ErrorBody, description = "GS1_INVALID: `text`"),
    ))]
pub async fn parse_gs1(
    ctx: RequestContext,
    Auth(_p): Auth,
    ApiJson(req): ApiJson<ParseBarcodeRequest>,
) -> Result<Json<ParsedBarcodeDto>, ApiError> {
    let year = OffsetDateTime::now_utc().year();
    let (element_string, fields) =
        compliance::parse_barcode(&req.text, year).map_err(|e| ctx.err(e))?;
    Ok(Json(ParsedBarcodeDto {
        element_string,
        fields: fields.into_iter().map(Into::into).collect(),
    }))
}
