//! Sites, zones, bins and labels (warehouse plan Phase 2). Reading a site's zones and bins:
//! `warehouse.bins.manage`, `warehouse.labels.print` or `inventory.stock.read` at the site.
//! Generating, retiring and aliasing: `warehouse.bins.manage`. Labels: `warehouse.labels.print`.
//! Generating takes an `Idempotency-Key` (not for a dry run); retiring takes `expected_version`.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::AppError;
use medina_application::bins;
use medina_application::context::Page;
use medina_application::ports::bins::BinFilter;
use medina_domain::compliance::LabelKind;
use medina_domain::shared::ids::{BranchId, LocationId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::bins::{
    AddLocationAliasRequest, BinDto, BinPage, BinRangeDto, BinSiteDto, GenerateBinsRequest,
    GenerateBinsResult, LocationLookupDto, SetLocationActiveRequest, SiteZonesDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::label_pdf;

fn pdf(name: &str, bytes: Vec<u8>) -> impl IntoResponse + use<> {
    let name = format!("attachment; filename=\"{name}.pdf\"")
        .replace(|c: char| !c.is_ascii() || c.is_ascii_control(), "_");
    (
        [
            (header::CONTENT_TYPE, "application/pdf".to_owned()),
            (header::CONTENT_DISPOSITION, name),
        ],
        bytes,
    )
}

/// The demo mark while in demo mode.
async fn mark(
    state: &AppState,
    ctx: &RequestContext,
    p: &medina_application::identity::Principal,
) -> Result<Option<&'static str>, ApiError> {
    Ok(medina_application::compliance::status(&state.directory, p)
        .await
        .map_err(|e| ctx.err(e))?
        .watermark)
}

/// A site and its zones, with bin counts. Old locations show as their own zone.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/zones", operation_id = "list_site_zones", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path)),
    responses((status = 200, body = SiteZonesDto), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn zones(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<SiteZonesDto>, ApiError> {
    let branch = BranchId::from_uuid(id);
    let site = bins::bin_site(&state.directory, &p, branch)
        .await
        .map_err(|e| ctx.err(e))?;
    let zones = bins::zones(&state.directory, &p, branch)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(SiteZonesDto {
        site: BinSiteDto::from(&site),
        zones: zones.into_iter().map(Into::into).collect(),
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BinQuery {
    /// `H3-PICK`, `NBO-PICK`, or an old location's code.
    pub zone: Option<String>,
    /// One aisle letter.
    pub aisle: Option<String>,
    pub active: Option<bool>,
    /// Part of the code.
    pub code: Option<String>,
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

impl BinQuery {
    fn filter(&self) -> BinFilter {
        BinFilter {
            zone: self.zone.clone(),
            aisle: self.aisle.clone(),
            active: self.active,
            code: self.code.clone(),
        }
    }
}

/// A site's locations, in the order they were made (walking order within a zone).
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/bins", operation_id = "list_bins", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), BinQuery),
    responses((status = 200, body = BinPage), (status = 403, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<BinQuery>,
) -> Result<Json<BinPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let r = bins::list_bins(
        &state.directory,
        &p,
        BranchId::from_uuid(id),
        &q.filter(),
        page,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(BinPage {
        items: r.items.into_iter().map(Into::into).collect(),
        next_cursor: r.next_cursor,
    }))
}

/// The plan's HQ planning layout (section 6): 2,101 bins, for the generator to start from.
/// Planning sizes, not a survey: edit before generating. Any member.
#[utoipa::path(get, path = "/api/v1/warehouse/bin-layouts/hq", operation_id = "hq_bin_layout", tag = "warehouse", security(("bearer" = [])),
    responses((status = 200, body = Vec<BinRangeDto>)))]
pub async fn hq_layout(Auth(_p): Auth) -> Json<Vec<BinRangeDto>> {
    Json(bins::hq_layout().into_iter().map(Into::into).collect())
}

/// Makes the site's bins from ranges. Codes already there are left untouched, so a run can be
/// repeated. With `dry_run`, only checks and counts.
#[utoipa::path(post, path = "/api/v1/branches/{branch_id}/bins/generate", operation_id = "generate_bins", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), ("Idempotency-Key" = Option<String>, Header, description = "Required unless `dry_run`")),
    request_body = GenerateBinsRequest,
    responses(
        (status = 200, body = GenerateBinsResult),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `ranges[i].…`, or `branch_id` (no site code)"),
    ))]
pub async fn generate(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<GenerateBinsRequest>,
) -> Result<Json<GenerateBinsResult>, ApiError> {
    let key = if req.dry_run {
        None
    } else {
        Some(idempotency_key(
            &headers,
            &ctx,
            "warehouse.bins.generate",
            &id.to_string(),
            &req,
        )?)
    };
    let ranges = req
        .ranges
        .into_iter()
        .enumerate()
        .map(|(i, r)| r.into_range(i))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|(f, m)| ctx.err(AppError::field(f, m)))?;
    let (outcome, total) = bins::generate(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        BranchId::from_uuid(id),
        &ranges,
        req.dry_run,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(GenerateBinsResult::of(outcome, total, req.dry_run)))
}

/// Retires a location (no stock may be in it) or reopens it, with a reason. Codes never change.
#[utoipa::path(patch, path = "/api/v1/locations/{location_id}/active", operation_id = "set_location_active", tag = "warehouse", security(("bearer" = [])),
    params(("location_id" = Uuid, Path)),
    request_body = SetLocationActiveRequest,
    responses(
        (status = 200, body = BinDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or BIN_HAS_STOCK"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `reason`, `active`"),
    ))]
pub async fn set_active(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<SetLocationActiveRequest>,
) -> Result<Json<BinDto>, ApiError> {
    let b = bins::set_active(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        LocationId::from_uuid(id),
        req.active,
        req.expected_version,
        Some(&req.reason),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(b.into()))
}

/// Maps an old code (printed on an old label) to this location, so the old label still scans.
#[utoipa::path(post, path = "/api/v1/locations/{location_id}/aliases", operation_id = "add_location_alias", tag = "warehouse", security(("bearer" = [])),
    params(("location_id" = Uuid, Path)),
    request_body = AddLocationAliasRequest,
    responses(
        (status = 201, body = BinDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "DUPLICATE_ALIAS, or ALIAS_IS_LIVE: an open location has that code"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `alias`, `reason`"),
    ))]
pub async fn add_alias(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<AddLocationAliasRequest>,
) -> Result<(StatusCode, Json<BinDto>), ApiError> {
    let b = bins::add_alias(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        LocationId::from_uuid(id),
        &req.alias,
        Some(&req.reason),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(b.into())))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LookupQuery {
    /// The code as scanned or typed.
    pub code: String,
}

/// What a scanned location code leads to: an open location, else the bin an old code maps
/// to, else a retired location (shown as retired).
#[utoipa::path(get, path = "/api/v1/locations/lookup", operation_id = "lookup_location", tag = "warehouse", security(("bearer" = [])),
    params(LookupQuery),
    responses((status = 200, body = LocationLookupDto), (status = 404, body = ErrorBody)))]
pub async fn lookup(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<LookupQuery>,
) -> Result<Json<LocationLookupDto>, ApiError> {
    let m = bins::lookup(&state.directory, &p, &q.code)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(m.into()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LabelQuery {
    /// `H3-PICK`, `NBO-PICK`.
    pub zone: Option<String>,
    pub aisle: Option<String>,
    /// Part of the code; one exact code prints one label.
    pub code: Option<String>,
    /// Retired bins too. Default: open bins only.
    pub include_retired: Option<bool>,
}

impl LabelQuery {
    fn filter(&self) -> BinFilter {
        BinFilter {
            zone: self.zone.clone(),
            aisle: self.aisle.clone(),
            active: if self.include_retired.unwrap_or(false) {
                None
            } else {
                Some(true)
            },
            code: self.code.clone(),
        }
    }
}

/// Bin labels (Code 128, 14 to an A4 sheet of 99 × 38 mm stickers), in code order.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/bins/labels", operation_id = "print_bin_labels", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), LabelQuery),
    responses(
        (status = 200, description = "The labels (.pdf)", content_type = "application/pdf", body = Vec<u8>),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `zone` (nothing to print, or too many)"),
    ))]
pub async fn bin_labels(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<LabelQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let (site, found) = bins::labels(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        BranchId::from_uuid(id),
        &q.filter(),
        "bin_labels",
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let mark = mark(&state, &ctx, &p).await?;
    let bytes =
        label_pdf::bin_labels(&site, &found, mark).map_err(|m| ctx.err(AppError::internal(m)))?;
    let name = format!(
        "bin-labels-{}",
        q.zone.as_deref().unwrap_or(&site.branch_code)
    );
    Ok(pdf(&name, bytes))
}

/// Aisle signs, one A4 page per aisle of the chosen bins.
#[utoipa::path(get, path = "/api/v1/branches/{branch_id}/bins/aisle-signs", operation_id = "print_aisle_signs", tag = "warehouse", security(("bearer" = [])),
    params(("branch_id" = Uuid, Path), LabelQuery),
    responses(
        (status = 200, description = "The signs (.pdf)", content_type = "application/pdf", body = Vec<u8>),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn aisle_signs(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<LabelQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let (site, found) = bins::labels(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        BranchId::from_uuid(id),
        &q.filter(),
        "aisle_signs",
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let mark = mark(&state, &ctx, &p).await?;
    let bytes = label_pdf::aisle_signs(&site, &found, mark);
    let name = format!(
        "aisle-signs-{}",
        q.zone.as_deref().unwrap_or(&site.branch_code)
    );
    Ok(pdf(&name, bytes))
}

/// An issued label as a PDF: zone signs as GS1 DataMatrix, ship-to and SSCC labels as GS1-128.
/// It prints the codes it was issued with, and the demo mark if it was issued in demo mode.
/// Requires `compliance.read`, or `warehouse.labels.print` at the label's site.
#[utoipa::path(get, path = "/api/v1/compliance/labels/{label_id}/pdf", operation_id = "print_compliance_label", tag = "compliance", security(("bearer" = [])),
    params(("label_id" = Uuid, Path)),
    responses(
        (status = 200, description = "The label (.pdf)", content_type = "application/pdf", body = Vec<u8>),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn issued_label_pdf(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let label = medina_application::compliance::printable_label(&state.directory, &p, id)
        .await
        .map_err(|e| ctx.err(e))?;
    let site = bins::bin_site_for_label(&state.directory, &p, label.branch_id)
        .await
        .map_err(|e| ctx.err(e))?;
    let parsed = medina_domain::gs1::parse(&label.element_string)
        .map_err(|e| ctx.err(AppError::internal(e.to_string())))?;
    let raw = parsed.to_raw();
    let mark = label
        .demo
        .then_some(medina_domain::compliance::DEMO_WATERMARK);
    let bytes = match label.kind {
        LabelKind::Zone => {
            let zone = label.zone.clone().unwrap_or_default();
            let zone_type = bins::zone_type_of(&state.directory, &p, label.branch_id, &zone)
                .await
                .map_err(|e| ctx.err(e))?;
            label_pdf::zone_sign(&site, &zone, zone_type, &raw, &label.element_string, mark)
        }
        LabelKind::ShipTo => {
            label_pdf::gs1_128_label("SHIP TO", &label.town, &raw, &label.element_string, mark)
        }
        LabelKind::Sscc => label_pdf::gs1_128_label(
            &format!("SSCC  {}", label.site_code),
            &label.town,
            &raw,
            &label.element_string,
            mark,
        ),
    }
    .map_err(|m| ctx.err(AppError::internal(m)))?;
    Ok(pdf(
        &format!("label-{}-{}", label.kind.as_str(), label.site_code),
        bytes,
    ))
}
