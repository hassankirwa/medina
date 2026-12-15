//! Products module, phase 1 (product owner, 2026-12-05).
//!
//! - Categories and profiles: `catalogue.read` reads, `catalogue.draft` writes. No approval
//!   step for profile edits in phase 1 (BD-41, provisional); every change is versioned and
//!   audited. A profile can be written while its product is a draft or approved.
//! - Reorder rules: read with `inventory.stock.read` at the branch, kept with
//!   `inventory.rules.manage` there.
//! - Stock reads cover the caller's branches with `inventory.stock.read` (or the one branch
//!   asked for); lot numbers and expiry dates need `inventory.batch.read` too.
//! - Phase 2: wholesale prices with pricing read, cost, margin and value at cost with
//!   `pricing.manage` or `pricing.approve` (BD-43), null otherwise.
//! - Inventory overview (inventory module, 2026-12-15): `inventory.stock.read` only, the same
//!   stock figures as the catalogue overview plus transfers and ledger activity.

use medina_domain::catalogue::lifecycle::CatalogueStatus;
use medina_domain::catalogue::profile::{
    MAX_PPB_CHARS, MAX_STORAGE_CHARS, Schedule, category_name, optional_text,
};
use medina_domain::identity::Permission;
use medina_domain::inventory::ReorderLevels;
use medina_domain::shared::ids::{BranchId, PostingId, ProductCategoryId, ProductId, SkuId};
use uuid::Uuid;

use crate::catalogue::{list_text, visible_statuses};
use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::organization::get_branch;
use crate::ports::pricing::PriceStore;
use crate::ports::products::{
    BatchFilter, BatchKey, BatchStock, BranchStock, InventoryActivity, Movement, ProductCategory,
    ProductFilter, ProductPage, ProductProfile, ProductStore, ProductsOverview, ProfileValues,
    ReadScope, ReorderRule, StockOverview,
};
use crate::ports::settings::SettingsStore;
use crate::ports::store::OrganizationStore;
use crate::pricing::{can_read_cost, can_read_prices};

/// Page sizes for the lists here: 1-200, default 50.
fn page_limit(limit: Option<u32>) -> AppResult<u32> {
    let limit = limit.unwrap_or(50);
    if (1..=200).contains(&limit) {
        Ok(limit)
    } else {
        Err(AppError::field("limit", "must be between 1 and 200"))
    }
}

/// The branches a read covers: the one asked for (not found outside the caller's branches,
/// forbidden without `permission` there), or every branch where the caller holds every one
/// of `permissions`. Without the first permission anywhere, the read is forbidden.
async fn branches_with<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    permissions: &[Permission],
    only: Option<BranchId>,
) -> AppResult<Vec<BranchId>> {
    if let Some(branch) = only {
        get_branch(store, principal, branch).await?;
        for p in permissions {
            principal.require_at(*p, branch)?;
        }
        return Ok(vec![branch]);
    }
    for p in permissions {
        if !principal.access.has(*p) {
            return Err(AppError::Forbidden(format!("missing permission {p}")));
        }
    }
    Ok(store
        .list_branches(principal.organization_id())
        .await?
        .into_iter()
        .map(|b| b.id)
        .filter(|b| {
            permissions
                .iter()
                .all(|p| principal.require_at(*p, *b).is_ok())
        })
        .collect())
}

/// Stock and batch branches for a catalogue read: empty when the caller reads no stock.
async fn read_scope<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    only: Option<BranchId>,
) -> AppResult<ReadScope> {
    if only.is_none() && !principal.access.has(Permission::StockRead) {
        return Ok(ReadScope::default());
    }
    let stock = branches_with(store, principal, &[Permission::StockRead], only).await?;
    let batches = stock
        .iter()
        .copied()
        .filter(|b| principal.require_at(Permission::BatchRead, *b).is_ok())
        .collect();
    Ok(ReadScope {
        stock,
        batches,
        ..ReadScope::default()
    })
}

/// The read scope with cost and prices as the caller may see them (BD-43): prices as in force
/// today at the branch asked for, or at the main warehouse.
async fn priced_scope<S: OrganizationStore + PriceStore>(
    store: &S,
    principal: &Principal,
    only: Option<BranchId>,
) -> AppResult<ReadScope> {
    let mut scope = read_scope(store, principal, only).await?;
    scope.cost = can_read_cost(principal);
    let prices = match only {
        Some(b) => scope.cost || principal.require_at(Permission::PriceQuote, b).is_ok(),
        None => can_read_prices(principal),
    };
    if prices {
        scope.price_day = Some(store.local_date(principal.organization_id(), only).await?);
    }
    Ok(scope)
}

// ---------------------------------------------------------------------------------------
// Categories and profiles
// ---------------------------------------------------------------------------------------

pub async fn list_categories<S: ProductStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<ProductCategory>> {
    principal.require(Permission::CatalogueRead)?;
    store.list_categories(principal.organization_id()).await
}

pub async fn create_category<S: ProductStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    name: &str,
) -> AppResult<ProductCategory> {
    principal.require(Permission::CatalogueDraft)?;
    let name = category_name(name)?;
    store
        .create_category(&principal.command(request_id, Some(idempotency)), &name)
        .await
}

/// A product the caller may see: approved ones for readers, any status for those who draft
/// or review. Others are not found.
async fn visible_product<S: ProductStore>(
    store: &S,
    principal: &Principal,
    product: ProductId,
) -> AppResult<CatalogueStatus> {
    principal.require(Permission::CatalogueRead)?;
    match store
        .product_status(principal.organization_id(), product)
        .await?
    {
        Some(s) if visible_statuses(&principal.access).contains(&s) => Ok(s),
        _ => Err(AppError::NotFound("product")),
    }
}

pub async fn get_profile<S: ProductStore>(
    store: &S,
    principal: &Principal,
    product: ProductId,
) -> AppResult<ProductProfile> {
    visible_product(store, principal, product).await?;
    store
        .get_profile(principal.organization_id(), product)
        .await
}

/// A profile as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileInput {
    pub category_id: Option<ProductCategoryId>,
    pub schedule: Option<String>,
    pub ppb_registration_number: Option<String>,
    pub storage_instructions: Option<String>,
    pub cold_chain: bool,
    pub general_sale: bool,
}

/// Every field of a profile that is wrong, or the values to write.
pub fn profile_values(input: &ProfileInput) -> AppResult<ProfileValues> {
    let mut errors = Vec::new();
    let mut push = |e: medina_domain::catalogue::CatalogueError| {
        errors.push(FieldError {
            field: e.field().unwrap_or("body").into(),
            message: e.to_string(),
        })
    };
    let schedule = match input.schedule.as_deref() {
        None => None,
        Some(s) => s.parse::<Schedule>().map_err(&mut push).ok(),
    };
    let ppb = optional_text(
        "ppb_registration_number",
        input.ppb_registration_number.as_deref(),
        MAX_PPB_CHARS,
    )
    .map_err(&mut push)
    .ok()
    .flatten();
    let storage = optional_text(
        "storage_instructions",
        input.storage_instructions.as_deref(),
        MAX_STORAGE_CHARS,
    )
    .map_err(&mut push)
    .ok()
    .flatten();
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    Ok(ProfileValues {
        category: input.category_id,
        schedule,
        ppb_registration_number: ppb,
        storage_instructions: storage,
        cold_chain: input.cold_chain,
        general_sale: input.general_sale,
    })
}

/// Writes a product's whole profile. Needs `catalogue.draft`; the product must be a draft
/// or approved (checked again under lock by the store).
pub async fn write_profile<S: ProductStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    product: ProductId,
    expected_version: i32,
    input: &ProfileInput,
) -> AppResult<ProductProfile> {
    principal.require(Permission::CatalogueDraft)?;
    visible_product(store, principal, product).await?;
    let values = profile_values(input)?;
    if expected_version < 0 {
        return Err(AppError::field(
            "expected_version",
            "is the profile's `version` you last read (0 before the first write)",
        ));
    }
    store
        .write_profile(
            &principal.command(request_id, Some(idempotency)),
            product,
            expected_version,
            &values,
        )
        .await
}

// ---------------------------------------------------------------------------------------
// Reorder rules and stock by branch
// ---------------------------------------------------------------------------------------

async fn existing_sku<S: ProductStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
) -> AppResult<CatalogueStatus> {
    store
        .sku_status(principal.organization_id(), sku)
        .await?
        .ok_or(AppError::NotFound("sku"))
}

fn levels(reorder_at: i64, max: i64) -> AppResult<ReorderLevels> {
    ReorderLevels::new(reorder_at, max).map_err(|e| AppError::field(e.field, e.message))
}

/// Sets a SKU's reorder rule at a branch. Needs `inventory.rules.manage` there. An inactive
/// SKU takes no new rules.
#[allow(clippy::too_many_arguments)]
pub async fn set_rule<S: ProductStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    branch: BranchId,
    sku: SkuId,
    expected_version: i32,
    reorder_at: i64,
    max: i64,
) -> AppResult<ReorderRule> {
    get_branch(store, principal, branch).await?;
    principal.require_at(Permission::ReorderRulesManage, branch)?;
    if existing_sku(store, principal, sku).await? == CatalogueStatus::Inactive {
        return Err(AppError::InvalidState(
            "an inactive SKU takes no reorder rule".into(),
        ));
    }
    let levels = levels(reorder_at, max)?;
    if expected_version < 0 {
        return Err(AppError::field(
            "expected_version",
            "is the rule's `version` you last read (0 for a new rule)",
        ));
    }
    store
        .set_rule(
            &principal.command(request_id, Some(idempotency)),
            branch,
            sku,
            expected_version,
            levels,
        )
        .await
}

/// Removes a SKU's reorder rule at a branch. Needs `inventory.rules.manage` there.
pub async fn remove_rule<S: ProductStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    branch: BranchId,
    sku: SkuId,
    expected_version: i32,
) -> AppResult<()> {
    get_branch(store, principal, branch).await?;
    principal.require_at(Permission::ReorderRulesManage, branch)?;
    existing_sku(store, principal, sku).await?;
    store
        .remove_rule(
            &principal.command(request_id, Some(idempotency)),
            branch,
            sku,
            expected_version,
        )
        .await
}

/// One SKU at each branch the caller reads stock at, with its rule and status, and whether
/// the caller may change the rule there.
pub async fn sku_branch_stock<S: ProductStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
    only: Option<BranchId>,
) -> AppResult<Vec<(BranchStock, bool)>> {
    let branches = branches_with(store, principal, &[Permission::StockRead], only).await?;
    existing_sku(store, principal, sku).await?;
    let rows = store
        .sku_branch_stock(principal.organization_id(), sku, &branches)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let manage = principal
                .require_at(Permission::ReorderRulesManage, r.branch_id)
                .is_ok();
            (r, manage)
        })
        .collect())
}

// ---------------------------------------------------------------------------------------
// Catalogue with stock, overview, batches and movements
// ---------------------------------------------------------------------------------------

/// What the product list was asked for, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductQuery {
    pub status: Option<CatalogueStatus>,
    pub text: Option<String>,
    pub category: Option<ProductCategoryId>,
    pub schedule: Option<Schedule>,
    pub stock_status: Option<crate::ports::products::ProductStockStatus>,
    pub expiring: bool,
    pub branch: Option<BranchId>,
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// Products by name with profile and stock. Needs `catalogue.read`; stock is shown over the
/// caller's stock branches (none: stock is null). Filtering by stock status needs stock
/// access, by expiry batch access.
pub async fn list_products<S: ProductStore + OrganizationStore + PriceStore + SettingsStore>(
    store: &S,
    principal: &Principal,
    query: &ProductQuery,
) -> AppResult<(ProductPage, Vec<BranchId>)> {
    principal.require(Permission::CatalogueRead)?;
    let limit = page_limit(query.limit)?;
    let text = list_text(query.text.as_deref())?.map(str::to_owned);
    let scope = priced_scope(store, principal, query.branch).await?;
    if query.stock_status.is_some() && scope.stock.is_empty() {
        return Err(AppError::Forbidden(
            "filtering by stock status needs inventory.stock.read at a branch".into(),
        ));
    }
    if query.expiring && scope.batches.is_empty() {
        return Err(AppError::Forbidden(
            "filtering by expiry needs inventory.batch.read at a branch".into(),
        ));
    }
    let visible = visible_statuses(&principal.access);
    let statuses = match query.status {
        Some(s) if visible.contains(&s) => vec![s],
        Some(_) => {
            return Ok((
                ProductPage {
                    items: Vec::new(),
                    total: 0,
                    next_cursor: None,
                },
                scope.stock,
            ));
        }
        // Without a status, the catalogue as it is in use: approved products.
        None => vec![CatalogueStatus::Approved],
    };
    let filter = ProductFilter {
        statuses,
        text,
        category: query.category,
        schedule: query.schedule,
        stock_status: query.stock_status,
        expiring: query.expiring,
    };
    let mut page = store
        .list_products(
            principal.organization_id(),
            &filter,
            &scope,
            query.after,
            limit,
        )
        .await?;
    // The margin flag on the exact margin, as the price screens decide it (review 2026-12-06).
    if scope.cost {
        let settings =
            match crate::settings::effective_pricing(store, principal.organization_id()).await {
                Ok((_, s)) => Some(s),
                // No approved settings yet: nothing to flag against.
                Err(AppError::Precondition {
                    code: "PRICING_SETTINGS_NOT_APPROVED",
                    ..
                }) => None,
                Err(e) => return Err(e),
            };
        if let Some(settings) = settings {
            for sku in page.items.iter_mut().flat_map(|p| p.skus.iter_mut()) {
                if let Some(w) = &sku.wholesale {
                    // The organization list's price, on the company's cost (BD-44).
                    let costs = medina_domain::pricing::CostBasis::new(
                        medina_domain::pricing::Seller::Organization,
                        medina_domain::pricing::unit_cost(sku.average_cost, w.base_quantity),
                        Some(&settings),
                    );
                    sku.margin_flagged =
                        medina_domain::pricing::check(w.price, costs, Some(&settings))
                            .margin_flagged;
                }
            }
        }
    }
    Ok((page, scope.stock))
}

/// Summary figures for the catalogue. Needs `catalogue.read`; stock figures need
/// `inventory.stock.read` somewhere (null otherwise).
pub async fn overview<S: ProductStore + OrganizationStore + PriceStore>(
    store: &S,
    principal: &Principal,
    only: Option<BranchId>,
) -> AppResult<(ProductsOverview, Vec<BranchId>)> {
    principal.require(Permission::CatalogueRead)?;
    let scope = priced_scope(store, principal, only).await?;
    let figures = store.overview(principal.organization_id(), &scope).await?;
    Ok((figures, scope.stock))
}

/// The inventory overview: stock figures and activity over the caller's stock branches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventoryOverview {
    pub stock: StockOverview,
    pub activity: InventoryActivity,
    pub stock_branches: Vec<BranchId>,
}

/// Figures for the inventory module's overview. Needs `inventory.stock.read` (not
/// `catalogue.read`) at the branch asked for, or covers every branch where the caller holds
/// it. Batch figures need `inventory.batch.read` (null without it anywhere), value at cost
/// `pricing.manage` or `pricing.approve` (BD-43).
pub async fn inventory_overview<S: ProductStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    only: Option<BranchId>,
) -> AppResult<InventoryOverview> {
    let stock = branches_with(store, principal, &[Permission::StockRead], only).await?;
    // The role without a branch granted reads stock nowhere.
    if stock.is_empty() {
        return Err(AppError::Forbidden(format!(
            "missing permission {} at any branch",
            Permission::StockRead
        )));
    }
    let batches = stock
        .iter()
        .copied()
        .filter(|b| principal.require_at(Permission::BatchRead, *b).is_ok())
        .collect();
    let scope = ReadScope {
        stock,
        batches,
        cost: can_read_cost(principal),
        ..ReadScope::default()
    };
    let figures = store.overview(principal.organization_id(), &scope).await?;
    let activity = store
        .inventory_activity(principal.organization_id(), &scope)
        .await?;
    Ok(InventoryOverview {
        // Some whenever a stock branch is in scope.
        stock: figures.stock.unwrap_or_default(),
        activity,
        stock_branches: scope.stock,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchPage {
    pub items: Vec<BatchStock>,
    pub next: Option<BatchKey>,
}

/// Batch stock with lot and expiry across the branches where the caller reads both stock and
/// batches (or the one branch asked for).
pub async fn list_batches<S: ProductStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    only: Option<BranchId>,
    filter: &BatchFilter,
    after: Option<BatchKey>,
    limit: Option<u32>,
) -> AppResult<BatchPage> {
    let branches = branches_with(
        store,
        principal,
        &[Permission::StockRead, Permission::BatchRead],
        only,
    )
    .await?;
    let limit = page_limit(limit)?;
    let mut items = store
        .list_batches(
            principal.organization_id(),
            &branches,
            filter,
            after,
            limit + 1,
            can_read_cost(principal),
        )
        .await?;
    let next = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(BatchStock::key)
    } else {
        None
    };
    Ok(BatchPage { items, next })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovementPage {
    pub items: Vec<Movement>,
    /// Lot detail may be shown at these branches.
    pub batch_branches: Vec<BranchId>,
    pub next_before: Option<PostingId>,
}

/// Recent postings that moved one SKU, across the caller's stock branches, newest first.
pub async fn sku_movements<S: ProductStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
    only: Option<BranchId>,
    before: Option<PostingId>,
    limit: Option<u32>,
) -> AppResult<MovementPage> {
    let branches = branches_with(store, principal, &[Permission::StockRead], only).await?;
    existing_sku(store, principal, sku).await?;
    let limit = page_limit(limit)?;
    let mut items = store
        .sku_movements(
            principal.organization_id(),
            sku,
            &branches,
            before,
            limit + 1,
        )
        .await?;
    let next_before = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(|m| m.posting_id)
    } else {
        None
    };
    let batch_branches = branches
        .into_iter()
        .filter(|b| principal.require_at(Permission::BatchRead, *b).is_ok())
        .collect();
    Ok(MovementPage {
        items,
        batch_branches,
        next_before,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_reports_every_wrong_field() {
        let err = profile_values(&ProfileInput {
            schedule: Some("pharmacy".into()),
            ppb_registration_number: Some("x".repeat(51)),
            storage_instructions: Some("ok".into()),
            ..Default::default()
        })
        .unwrap_err();
        let AppError::Validation(fields) = err else {
            panic!("{err:?}")
        };
        let names: Vec<_> = fields.iter().map(|f| f.field.as_str()).collect();
        assert_eq!(names, ["schedule", "ppb_registration_number"]);
    }

    #[test]
    fn blank_profile_text_is_cleared() {
        let values = profile_values(&ProfileInput {
            schedule: Some("rx".into()),
            ppb_registration_number: Some("  ".into()),
            storage_instructions: Some(" Store below 25°C ".into()),
            cold_chain: true,
            ..Default::default()
        })
        .expect("valid");
        assert_eq!(values.schedule, Some(Schedule::Rx));
        assert_eq!(values.ppb_registration_number, None);
        assert_eq!(
            values.storage_instructions.as_deref(),
            Some("Store below 25°C")
        );
        assert!(values.cold_chain);
    }

    #[test]
    fn reorder_levels_name_the_wrong_field() {
        assert_eq!(
            levels(5, 5),
            Err(AppError::field("max", "must be above the reorder level"))
        );
        assert_eq!(levels(10, 40), Ok(ReorderLevels::new(10, 40).unwrap()));
    }
}
