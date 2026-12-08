//! Selling prices and price change requests (products module phase 2; BD-04, BD-42, BD-43).

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::pricing::PriceChangeFilter;
use medina_application::ports::store::OrganizationStore;
use medina_application::price_import::{self, ExportFile, ExportList, FileFormat};
use medina_application::pricing::{
    self, PriceChangeInput, PriceChangePatch as Patch, PriceChangeView, PriceLineInput,
    PriceListQuery as ListQuery,
};
use medina_domain::settings::{ProposalAction, ProposalStatus};
use medina_domain::shared::ids::{BranchId, PriceChangeId, PriceListId, SkuId, SkuPriceId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::prices::{
    BranchPricesDto, ImportedPriceChangeRequest, PriceChangeDto, PriceChangePage, PriceChangePatch,
    PriceChangeRequest, PriceChangeStepRequest, PriceChangeSummaryDto, PriceImportCheckDto,
    PriceLevelDto, PriceLineRequest, PriceListPageDto, SitePricesDto, SkuPriceDto, SkuPricePage,
    SkuPricesDto,
};
use crate::dto::pricing::{ProposalStatusDto, ProposalStepPath};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

fn lines(req: &[PriceLineRequest]) -> Vec<PriceLineInput> {
    req.iter()
        .map(|l| PriceLineInput {
            level: l.level.into(),
            unit_code: l.unit_code.clone(),
            price: l.price.clone(),
        })
        .collect()
}

pub(crate) async fn change_dto(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    view: PriceChangeView,
) -> Result<PriceChangeDto, ApiError> {
    let c = &view.change;
    let users = [c.created_by, c.updated_by]
        .into_iter()
        .chain(c.submitted_by)
        .chain(c.decided_by);
    let names = names::for_users(&state.directory, p, users)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(PriceChangeDto::new(view, &names))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SkuPricesQuery {
    /// Read what this site sells at today (its timezone): a branch's own price where it has
    /// one, else the organization's. Default: the organization list at the main warehouse.
    /// A quoter needs `pricing.quote` there.
    pub branch_id: Option<Uuid>,
}

/// A SKU's selling prices in force today per level and sale unit (at `branch_id`, its own
/// price where it has one, else the organization's; each price says which), those approved
/// to start later, and its sale units. Requires `pricing.manage`, `pricing.approve` or
/// `pricing.quote`. Cost, markup, margin, minimum and flags need `pricing.manage` or
/// `pricing.approve` (BD-43) and are null otherwise.
#[utoipa::path(get, path = "/api/v1/skus/{sku_id}/prices", operation_id = "get_sku_prices", tag = "pricing", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path), SkuPricesQuery),
    responses(
        (status = 200, body = SkuPricesDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "SKU or branch not found"),
    ))]
pub async fn sku_prices(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(sku_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<SkuPricesQuery>,
) -> Result<Json<SkuPricesDto>, ApiError> {
    let prices = pricing::sku_prices(
        &state.directory,
        &p,
        SkuId::from_uuid(sku_id),
        q.branch_id.map(BranchId::from_uuid),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let users = prices
        .in_force
        .iter()
        .chain(&prices.scheduled)
        .map(|l| l.price.approved_by)
        .collect::<Vec<_>>();
    let names = names::for_users(&state.directory, &p, users)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(SkuPricesDto::new(prices, &names)))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PriceHistoryQuery {
    /// A branch's own list; default the organization list.
    pub branch_id: Option<Uuid>,
    pub level: Option<PriceLevelDto>,
    pub unit_code: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_before` from the previous page.
    pub before: Option<Uuid>,
}

/// Every price the SKU has had or is scheduled to have, latest effective date first, with
/// the change that set it. Requires `pricing.manage`, `pricing.approve` or `pricing.quote`.
#[utoipa::path(get, path = "/api/v1/skus/{sku_id}/prices/history", operation_id = "list_sku_price_history", tag = "pricing", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path), PriceHistoryQuery),
    responses(
        (status = 200, body = SkuPricePage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn price_history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(sku_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<PriceHistoryQuery>,
) -> Result<Json<SkuPricePage>, ApiError> {
    let page = pricing::price_history(
        &state.directory,
        &p,
        SkuId::from_uuid(sku_id),
        q.branch_id.map(BranchId::from_uuid),
        q.level.map(Into::into),
        q.unit_code.as_deref(),
        q.before.map(SkuPriceId::from_uuid),
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names::for_users(
        &state.directory,
        &p,
        page.items.iter().map(|i| i.approved_by),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(SkuPricePage {
        items: page
            .items
            .into_iter()
            .map(|i| SkuPriceDto::new(i, None, &names))
            .collect(),
        next_before: page.next_before.map(|b| b.as_uuid()),
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PriceChangeQuery {
    pub status: Option<ProposalStatusDto>,
    pub sku_id: Option<Uuid>,
    /// Only changes to this branch's own prices.
    pub branch_id: Option<Uuid>,
    /// Only the requests of this customer price agreement (its id).
    pub agreement_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_before` from the previous page.
    pub before: Option<Uuid>,
}

/// Price change requests, newest first. Requires `pricing.manage` or `pricing.approve`.
#[utoipa::path(get, path = "/api/v1/price-changes", operation_id = "list_price_changes", tag = "pricing", security(("bearer" = [])),
    params(PriceChangeQuery),
    responses(
        (status = 200, body = PriceChangePage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PriceChangeQuery>,
) -> Result<Json<PriceChangePage>, ApiError> {
    let status = q.status.map(|s| match s {
        ProposalStatusDto::Draft => ProposalStatus::Draft,
        ProposalStatusDto::Submitted => ProposalStatus::Submitted,
        ProposalStatusDto::Approved => ProposalStatus::Approved,
        ProposalStatusDto::Rejected => ProposalStatus::Rejected,
        ProposalStatusDto::Withdrawn => ProposalStatus::Withdrawn,
    });
    let filter = PriceChangeFilter {
        status,
        sku: q.sku_id.map(SkuId::from_uuid),
        branch: q.branch_id.map(BranchId::from_uuid),
        agreement: q.agreement_id.map(PriceListId::from_uuid),
    };
    let (page, skus, today) = pricing::list_changes(
        &state.directory,
        &p,
        &filter,
        q.before.map(PriceChangeId::from_uuid),
        q.limit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let users = page
        .items
        .iter()
        .flat_map(|c| [Some(c.created_by), c.decided_by])
        .flatten()
        .collect::<Vec<_>>();
    let names = names::for_users(&state.directory, &p, users)
        .await
        .map_err(|e| ctx.err(e))?;
    let branches = state
        .directory
        .list_branches(p.organization_id())
        .await
        .map_err(|e| ctx.err(e))?;
    let mut items = Vec::with_capacity(page.items.len());
    for c in page.items {
        let sku = skus.iter().find(|s| Some(s.id) == c.sku_id);
        let site = c.branch_id.or(c.agreement.as_ref().map(|a| a.branch_id));
        let branch = branches.iter().find(|b| Some(b.id) == site);
        items.push(PriceChangeSummaryDto::new(c, sku, branch, &names));
    }
    Ok(Json(PriceChangePage {
        items,
        next_before: page.next_before.map(|b| b.as_uuid()),
        as_of: today.to_string(),
    }))
}

/// Drafts a price change for one SKU on the organization list or, with `branch_id`, on a
/// branch's own list: one or more prices (level and sale unit), an effective date and a
/// reason. Prices are rounded by the approved pricing setting. Requires
/// `pricing.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/price-changes", operation_id = "create_price_change", tag = "pricing", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = PriceChangeRequest,
    responses(
        (status = 201, body = PriceChangeDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PRICING_SETTINGS_NOT_APPROVED, INVALID_STATE (SKU not approved) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field (`branch_id` for the main warehouse or an inactive branch, `effective_from`, `reason`, `lines[i].unit_code`, `lines[i].price`)"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<PriceChangeRequest>,
) -> Result<(StatusCode, Json<PriceChangeDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "pricing.price_change.create", "", &req)?;
    let view = pricing::create_change(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &PriceChangeInput {
            sku: SkuId::from_uuid(req.sku_id),
            branch: req.branch_id.map(BranchId::from_uuid),
            effective_from: req.effective_from.clone(),
            reason: Some(req.reason.clone()),
            lines: lines(&req.lines),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(change_dto(&state, &ctx, &p, view).await?),
    ))
}

/// One price change: each new price against the price in force today, change %, and margin
/// now and new against the latest weighted-average cost. Requires `pricing.manage` or
/// `pricing.approve`.
#[utoipa::path(get, path = "/api/v1/price-changes/{price_change_id}", operation_id = "get_price_change", tag = "pricing", security(("bearer" = [])),
    params(("price_change_id" = Uuid, Path)),
    responses(
        (status = 200, body = PriceChangeDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PriceChangeDto>, ApiError> {
    let view = pricing::get_change(&state.directory, &p, PriceChangeId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(change_dto(&state, &ctx, &p, view).await?))
}

/// Edits a draft. Requires `pricing.manage` and `expected_version`; the editor can no longer
/// approve it.
#[utoipa::path(patch, path = "/api/v1/price-changes/{price_change_id}", operation_id = "update_price_change", tag = "pricing", security(("bearer" = [])),
    params(("price_change_id" = Uuid, Path)),
    request_body = PriceChangePatch,
    responses(
        (status = 200, body = PriceChangeDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (no longer a draft) or PRICING_SETTINGS_NOT_APPROVED"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PriceChangePatch>,
) -> Result<Json<PriceChangeDto>, ApiError> {
    let view = pricing::update_change(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        PriceChangeId::from_uuid(id),
        req.expected_version,
        &Patch {
            effective_from: req.effective_from.clone(),
            reason: req.reason.clone(),
            lines: req.lines.as_deref().map(lines),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(change_dto(&state, &ctx, &p, view).await?))
}

/// Submits, approves, rejects or withdraws a price change at `expected_version`, under a
/// lock. Submit and withdraw need `pricing.manage`; approve and reject `pricing.approve`,
/// never by whoever drafted, edited or submitted it. Approving checks each price against the
/// approved setting and the cost at that moment: one under the branch minimum (branch cost ×
/// (1 + branch-selling markup); an organization price meets it too), or with no cost, needs
/// `override_below_minimum` and a `comment`. A reject needs a `comment`.
/// Requires an `Idempotency-Key`. Approved prices take effect on `effective_from`.
#[utoipa::path(post, path = "/api/v1/price-changes/{price_change_id}/{step}", operation_id = "step_price_change", tag = "pricing", security(("bearer" = [])),
    params(
        ("price_change_id" = Uuid, Path),
        ("step" = ProposalStepPath, Path),
        ("Idempotency-Key" = String, Header),
    ),
    request_body = PriceChangeStepRequest,
    responses(
        (status = 200, body = PriceChangeDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, or SELF_APPROVAL: the approver drafted, edited or submitted it"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE, VERSION_CONFLICT, IDEMPOTENCY_CONFLICT, PRICING_SETTINGS_NOT_APPROVED, BELOW_MINIMUM_MARKUP (approve without the override), EFFECTIVE_DATE_PASSED, UNIT_CHANGED, AGREEMENT_ENDED, AGREEMENT_OVERLAPS or AGREEMENT_CHANGE_OPEN"),
        (status = 422, body = ErrorBody, description = "A reject or override without a comment"),
    ))]
pub async fn step(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, ProposalStepPath)>,
    ApiJson(req): ApiJson<PriceChangeStepRequest>,
) -> Result<Json<PriceChangeDto>, ApiError> {
    let action = ProposalAction::from(step);
    let operation = format!("pricing.price_change.{action}");
    let key = idempotency_key(&headers, &ctx, &operation, &id.to_string(), &req)?;
    let view = pricing::step_change(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        PriceChangeId::from_uuid(id),
        req.expected_version,
        action,
        req.comment.as_deref(),
        req.override_below_minimum,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(change_dto(&state, &ctx, &p, view).await?))
}

/// A SKU's selling prices at every active site, main warehouse first: each branch's own
/// price where it has one, else the organization's (BD-44). Requires `pricing.manage`,
/// `pricing.approve` or `pricing.quote` (a quoter sees the sites they quote at). Figures
/// need `pricing.manage` or `pricing.approve`: the main warehouse's on the company's cost,
/// a branch's on its branch cost.
#[utoipa::path(get, path = "/api/v1/skus/{sku_id}/branch-prices", operation_id = "get_sku_branch_prices", tag = "pricing", security(("bearer" = [])),
    params(("sku_id" = Uuid, Path)),
    responses(
        (status = 200, body = BranchPricesDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn branch_prices(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(sku_id): ApiPath<Uuid>,
) -> Result<Json<BranchPricesDto>, ApiError> {
    let (sku, sites, cost) = pricing::branch_prices(&state.directory, &p, SkuId::from_uuid(sku_id))
        .await
        .map_err(|e| ctx.err(e))?;
    let users = sites
        .iter()
        .flat_map(|s| s.prices.iter().map(|p| p.price.approved_by))
        .collect::<Vec<_>>();
    let names = names::for_users(&state.directory, &p, users)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(BranchPricesDto {
        sku_id: sku.id.as_uuid(),
        stock_code: sku.stock_code.to_string(),
        sku_label: sku.display_label,
        product_label: sku.product_label,
        cost: cost.map(Into::into),
        sites: sites
            .into_iter()
            .map(|s| SitePricesDto::new(s, &names))
            .collect(),
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PriceListQuery {
    /// One site; default every site you read.
    pub branch_id: Option<Uuid>,
    /// Default `wholesale`.
    pub level: Option<PriceLevelDto>,
    /// Only rows priced by the branch's own list.
    #[serde(default)]
    pub branch_only: bool,
    /// Rows under the branch minimum or with no cost to check. Cost readers only.
    #[serde(default)]
    pub below_minimum: bool,
    /// Rows whose margin is under the flag. Cost readers only.
    #[serde(default)]
    pub margin_flagged: bool,
    /// `next_offset` from the previous page.
    pub offset: Option<u32>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
}

/// The price lists screen: at each site, what each priced SKU and unit sells at at one level
/// today, from the branch's own list or the organization's, with counts for the filters.
/// Requires `pricing.manage`, `pricing.approve` or `pricing.quote`; figures and the cost
/// filters need `pricing.manage` or `pricing.approve`.
#[utoipa::path(get, path = "/api/v1/price-lists", operation_id = "list_price_list_rows", tag = "pricing", security(("bearer" = [])),
    params(PriceListQuery),
    responses(
        (status = 200, body = PriceListPageDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "Branch not found"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn price_list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PriceListQuery>,
) -> Result<Json<PriceListPageDto>, ApiError> {
    let page = pricing::price_list(
        &state.directory,
        &p,
        &ListQuery {
            branch: q.branch_id.map(BranchId::from_uuid),
            level: q.level.map(Into::into),
            branch_only: q.branch_only,
            below_minimum: q.below_minimum,
            margin_flagged: q.margin_flagged,
            offset: q.offset,
            limit: q.limit,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(page.into()))
}

/// The file format of a price list export.
#[derive(Debug, Clone, Copy, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriceFileFormatDto {
    Xlsx,
    Csv,
}

impl From<PriceFileFormatDto> for FileFormat {
    fn from(f: PriceFileFormatDto) -> Self {
        match f {
            PriceFileFormatDto::Xlsx => Self::Xlsx,
            PriceFileFormatDto::Csv => Self::Csv,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PriceExportQuery {
    /// A branch: what it sells at, its own prices else the organization's. Leave out for
    /// the organization list (cost readers only).
    pub branch_id: Option<Uuid>,
    /// One level; default both.
    pub level: Option<PriceLevelDto>,
    /// Default `xlsx`.
    pub format: Option<PriceFileFormatDto>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PriceTemplateQuery {
    /// Default `xlsx`.
    pub format: Option<PriceFileFormatDto>,
}

fn download(file: ExportFile) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, file.format.content_type().to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", file.file_name),
            ),
        ],
        file.bytes,
    )
}

/// One price list as a file to edit and import back (BD-45): `product_code`, `branch_code`,
/// `price_level` and today's price per row, with `new_price` and `effective_date` left
/// blank; cost columns for `pricing.manage` or `pricing.approve` only. Requires
/// `pricing.manage`, `pricing.approve`, or `pricing.quote` at the branch.
#[utoipa::path(get, path = "/api/v1/price-lists/export", operation_id = "export_price_list", tag = "pricing", security(("bearer" = [])),
    params(PriceExportQuery),
    responses(
        (status = 200, description = "The file (.xlsx or .csv)", content_type = "application/octet-stream", body = Vec<u8>),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "Branch not found"),
        (status = 422, body = ErrorBody, description = "The main warehouse has no list of its own"),
    ))]
pub async fn export_price_list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PriceExportQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let list = q.branch_id.map_or(ExportList::Organization, |b| {
        ExportList::Branch(BranchId::from_uuid(b))
    });
    let levels: Vec<medina_domain::pricing::PriceLevel> =
        q.level.map(Into::into).into_iter().collect();
    let file = price_import::export(
        &state.directory,
        &p,
        list,
        &levels,
        q.format.map_or(FileFormat::Xlsx, Into::into),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(download(file))
}

/// A blank import file: the columns an import reads and one example row. Requires
/// `pricing.manage`, `pricing.approve` or `pricing.quote`.
#[utoipa::path(get, path = "/api/v1/price-lists/template", operation_id = "price_import_template", tag = "pricing", security(("bearer" = [])),
    params(PriceTemplateQuery),
    responses(
        (status = 200, description = "The file (.xlsx or .csv)", content_type = "application/octet-stream", body = Vec<u8>),
        (status = 403, body = ErrorBody),
    ))]
pub async fn price_import_template(
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PriceTemplateQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let file = price_import::template(&p, q.format.map_or(FileFormat::Xlsx, Into::into))
        .map_err(|e| ctx.err(e))?;
    Ok(download(file))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ImportCheckQuery {
    /// The file's name: `.xlsx`, `.xls` or `.csv` decides how it is read.
    #[param(example = "mombasa-prices.xlsx")]
    pub file_name: String,
    /// `YYYY-MM-DD`; default today. Prices in force on it are what "no change" compares.
    pub effective_from: Option<String>,
    /// The file's column for each field; leave out to match by name.
    pub product_code: Option<String>,
    pub branch_code: Option<String>,
    pub price_level: Option<String>,
    pub new_price: Option<String>,
    pub effective_date: Option<String>,
}

/// Reads a price list file (the body: .xlsx, .xls or UTF-8 .csv, up to 10 MiB and 5,000
/// rows) and checks every row: product code, list, level and unit, the number, no change,
/// the branch minimum and the margin flag. Nothing is stored; send the Ok rows to
/// `POST /api/v1/price-changes/import`. Requires `pricing.manage`.
#[utoipa::path(post, path = "/api/v1/price-lists/import/check", operation_id = "check_price_import", tag = "pricing", security(("bearer" = [])),
    params(ImportCheckQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 200, body = PriceImportCheckDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PRICING_SETTINGS_NOT_APPROVED"),
        (status = 413, body = ErrorBody, description = "Over 10 MiB"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `file_name`, `file` (unreadable, empty, too many rows), `effective_from`, or `columns.<field>` when no column matches"),
    ))]
pub async fn check_price_import(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<ImportCheckQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Json<PriceImportCheckDto>, ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 10 MiB, or could not be read",
            &ctx,
        )
    })?;
    let checked = price_import::check_import(
        &state.directory,
        &p,
        &q.file_name,
        &body,
        q.effective_from.as_deref(),
        &price_import::ColumnChoice {
            product_code: q.product_code,
            branch_code: q.branch_code,
            price_level: q.price_level,
            new_price: q.new_price,
            effective_date: q.effective_date,
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(checked.into()))
}

/// Drafts one price change that sets many products' prices on one list: the Ok rows of a
/// checked import (BD-45). Every line is checked again as on a product's page. It is a
/// draft: nothing changes until it is submitted and approved. Requires `pricing.manage`,
/// an approved pricing setting and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/price-changes/import", operation_id = "create_imported_price_change", tag = "pricing", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = ImportedPriceChangeRequest,
    responses(
        (status = 201, body = PriceChangeDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "PRICING_SETTINGS_NOT_APPROVED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field (`branch_id`, `effective_from`, `reason`, `lines`, `lines[i].sku_id`, `lines[i].unit_code`, `lines[i].price`, `lines[i]`)"),
    ))]
pub async fn create_imported(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<ImportedPriceChangeRequest>,
) -> Result<(StatusCode, Json<PriceChangeDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "pricing.price_change.import", "", &req)?;
    let view = pricing::create_list_change(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &pricing::ListChangeInput {
            branch: req.branch_id.map(BranchId::from_uuid),
            effective_from: req.effective_from.clone(),
            reason: Some(req.reason.clone()),
            lines: req
                .lines
                .iter()
                .map(|l| pricing::ListLineInput {
                    sku: SkuId::from_uuid(l.sku_id),
                    level: l.level.into(),
                    unit_code: l.unit_code.clone(),
                    price: l.price.clone(),
                })
                .collect(),
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(change_dto(&state, &ctx, &p, view).await?),
    ))
}
