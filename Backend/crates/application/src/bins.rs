//! Sites, zones and bins (warehouse plan Phase 2, sections 6 and 13).
//!
//! - Generating and retiring bins and mapping old codes: `warehouse.bins.manage` at the site
//!   (admin, and the head of that branch or of the main warehouse).
//! - Printing labels: `warehouse.labels.print` at the site (also warehouse and branch staff).
//! - Reading a site's zones and bins: either of those, or `inventory.stock.read`, at the site.
//! - The generator makes only codes that are new; a code already there is left untouched, so a
//!   run can be repeated after the racks change.

use medina_domain::bins::{self, BinRange, SitePrefix};
use medina_domain::identity::Permission;
use medina_domain::organization::{BranchKind, LocationCode};
use medina_domain::settings::comment;
use medina_domain::shared::ids::{BranchId, LocationId};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::bins::{
    Bin, BinFilter, BinSite, BinStore, GenerateOutcome, LocationMatch, ZoneSummary,
};

/// The most labels in one PDF: a whole pick zone (1,620) fits.
pub const MAX_LABELS: u32 = 2000;

fn require_reader(p: &Principal, branch: BranchId) -> AppResult<()> {
    for permission in [
        Permission::WarehouseBinsManage,
        Permission::WarehouseLabelsPrint,
        Permission::StockRead,
    ] {
        if p.require_at(permission, branch).is_ok() {
            return Ok(());
        }
    }
    p.require_at(Permission::StockRead, branch)
}

fn bin_error(e: bins::BinError) -> AppError {
    AppError::field(e.field, e.message)
}

async fn site<S: BinStore>(store: &S, p: &Principal, branch: BranchId) -> AppResult<BinSite> {
    store
        .bin_site(p.organization_id(), branch)
        .await?
        .ok_or(AppError::NotFound("branch"))
}

/// Where the site's codes start: halls at the main warehouse, the site code at a branch.
pub fn prefix_of(site: &BinSite) -> AppResult<SitePrefix> {
    match site.kind {
        BranchKind::MainWarehouse => Ok(SitePrefix::Hq),
        BranchKind::Branch => {
            SitePrefix::branch(site.site_code.as_deref().unwrap_or("")).map_err(bin_error)
        }
    }
}

/// The site, for the screen and the labels.
pub async fn bin_site<S: BinStore>(
    store: &S,
    p: &Principal,
    branch: BranchId,
) -> AppResult<BinSite> {
    require_reader(p, branch)?;
    site(store, p, branch).await
}

/// The site of a label the caller may already print (checked by the caller).
pub async fn bin_site_for_label<S: BinStore>(
    store: &S,
    p: &Principal,
    branch: BranchId,
) -> AppResult<BinSite> {
    site(store, p, branch).await
}

/// The type of a zone of a site (`H1-QUAR` → quarantine), when it has bins.
pub async fn zone_type_of<S: BinStore>(
    store: &S,
    p: &Principal,
    branch: BranchId,
    zone: &str,
) -> AppResult<Option<medina_domain::bins::ZoneType>> {
    Ok(store
        .zones(p.organization_id(), branch)
        .await?
        .into_iter()
        .find(|z| z.zone_code.is_some() && z.zone.eq_ignore_ascii_case(zone.trim()))
        .map(|z| z.zone_type))
}

/// The plan's HQ planning layout, for the generator form to start from.
pub fn hq_layout() -> Vec<BinRange> {
    bins::hq_layout()
}

/// Makes the site's bins from `ranges`. With `dry_run`, checks and counts only.
pub async fn generate<S: BinStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: Option<IdempotencyKey>,
    branch: BranchId,
    ranges: &[BinRange],
    dry_run: bool,
) -> AppResult<(GenerateOutcome, usize)> {
    p.require_at(Permission::WarehouseBinsManage, branch)?;
    let site = site(store, p, branch).await?;
    let made = bins::generate(&prefix_of(&site)?, ranges).map_err(bin_error)?;
    let total = made.len();
    if dry_run {
        return Ok((
            GenerateOutcome {
                created: 0,
                already_there: 0,
            },
            total,
        ));
    }
    let idempotency = idempotency
        .ok_or_else(|| AppError::field("Idempotency-Key", "is required to generate bins"))?;
    let outcome = store
        .generate_bins(&p.command(request_id, Some(idempotency)), &site, &made)
        .await?;
    Ok((outcome, total))
}

pub async fn zones<S: BinStore>(
    store: &S,
    p: &Principal,
    branch: BranchId,
) -> AppResult<Vec<ZoneSummary>> {
    require_reader(p, branch)?;
    store.zones(p.organization_id(), branch).await
}

pub async fn list_bins<S: BinStore>(
    store: &S,
    p: &Principal,
    branch: BranchId,
    filter: &BinFilter,
    page: Page,
) -> AppResult<Paged<Bin>> {
    require_reader(p, branch)?;
    store.bins(p.organization_id(), branch, filter, page).await
}

/// The locations a label run prints, with the site; refuses an empty run and more than
/// [`MAX_LABELS`]. Records the print in the audit log.
pub async fn labels<S: BinStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    branch: BranchId,
    filter: &BinFilter,
    what: &str,
) -> AppResult<(BinSite, Vec<Bin>)> {
    p.require_at(Permission::WarehouseLabelsPrint, branch)?;
    let site = site(store, p, branch).await?;
    let mut found = store
        .bins_for_labels(p.organization_id(), branch, filter, MAX_LABELS + 1)
        .await?;
    // Only bins carry a printed code; locations from before bins are not labelled here.
    found.retain(|b| b.zone_code.is_some());
    if found.is_empty() {
        return Err(AppError::field("zone", "no bins match: nothing to print"));
    }
    if found.len() > MAX_LABELS as usize {
        return Err(AppError::field(
            "zone",
            format!("at most {MAX_LABELS} labels at a time: choose a zone or an aisle"),
        ));
    }
    store
        .record_print(&p.command(request_id, None), branch, what, found.len())
        .await?;
    Ok((site, found))
}

async fn bin_in_org<S: BinStore>(store: &S, p: &Principal, id: LocationId) -> AppResult<Bin> {
    store
        .get_bin(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("location"))
}

/// Retires (or reopens) a location, with a reason. A bin holding stock cannot be retired.
pub async fn set_active<S: BinStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    id: LocationId,
    active: bool,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<Bin> {
    let bin = bin_in_org(store, p, id).await?;
    p.require_at(Permission::WarehouseBinsManage, bin.branch_id)?;
    let reason = comment("reason", reason).map_err(|e| AppError::field("reason", e.to_string()))?;
    store
        .set_bin_active(
            &p.command(request_id, None),
            id,
            active,
            expected_version,
            &reason,
        )
        .await
}

/// Maps an old code (as printed on an old label) to a location, so the old label still scans.
pub async fn add_alias<S: BinStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    id: LocationId,
    alias: &str,
    reason: Option<&str>,
) -> AppResult<Bin> {
    let bin = bin_in_org(store, p, id).await?;
    p.require_at(Permission::WarehouseBinsManage, bin.branch_id)?;
    let alias = LocationCode::parse(alias).map_err(|_| {
        AppError::field(
            "alias",
            "must be a location code: A-Z, 0-9, '-', '_', '.', up to 40",
        )
    })?;
    if alias.as_str() == bin.code {
        return Err(AppError::field("alias", "is this location's own code"));
    }
    let reason = comment("reason", reason).map_err(|e| AppError::field("reason", e.to_string()))?;
    store
        .add_alias(&p.command(request_id, None), alias.as_str(), id, &reason)
        .await
}

/// What a scanned or typed location code leads to. The caller must be able to read the site
/// the code belongs to.
pub async fn lookup<S: BinStore>(store: &S, p: &Principal, code: &str) -> AppResult<LocationMatch> {
    let code = code.trim().to_ascii_uppercase();
    if code.is_empty() {
        return Err(AppError::field("code", "scan or type a location code"));
    }
    let found = store
        .lookup_code(p.organization_id(), &code)
        .await?
        .ok_or(AppError::NotFound("location"))?;
    require_reader(p, found.bin.branch_id).map_err(|_| AppError::NotFound("location"))?;
    Ok(found)
}
