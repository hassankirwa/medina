//! Selling prices and price change requests (products module phase 2; BD-04, BD-42, BD-43).
//!
//! - Prices are read with `pricing.manage`, `pricing.approve` or `pricing.quote` (at the
//!   branch asked for). Cost, markup, margin and stock value are finance's: they need
//!   `pricing.manage` or `pricing.approve` (BD-43), and are null for everyone else.
//! - A price is on the organization list or on one branch's own list (BD-44). A branch sells
//!   at its own price where it has one and at the organization price otherwise; the main
//!   warehouse sells from the organization list only.
//! - A change request covers one SKU on one list: one or more prices (level and sale unit), an effective
//!   date (today or later at every branch) and a reason. Finance drafts, edits, submits and
//!   withdraws it (`pricing.manage`); someone else with `pricing.approve` approves or
//!   rejects it, never a person who drafted, edited or submitted it (`SELF_APPROVAL`).
//! - Prices are rounded by the approved pricing setting when proposed; without an approved
//!   setting nothing is proposed or approved (`PRICING_SETTINGS_NOT_APPROVED`).
//! - At approval each price is checked against the weighted-average cost at that moment: a
//!   price under the branch minimum (branch cost × (1 + branch-selling markup), the branch
//!   cost being what the branch paid by transfer where it keeps its own average, else the
//!   transfer price of today's average; BD-23, BD-44, ADR 0014), or with no cost to check, needs
//!   `override_below_minimum` and a comment, both recorded. An organization price must meet
//!   it too, as every branch without its own price inherits it. A margin under the flag is
//!   shown, never refused.

use std::collections::BTreeSet;

use medina_domain::catalogue::lifecycle::CatalogueStatus;
use medina_domain::identity::Permission;
use medina_domain::organization::BranchKind;
use medina_domain::pricing::{
    self, CostBasis, MAX_IMPORT_LINES, MAX_LINES, PriceCheck, PriceLevel, Seller,
};
use medina_domain::settings::{PricingSettings, ProposalAction, comment, optional_comment};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, OrganizationId, PriceChangeId, PriceListId, SkuId, SkuPriceId,
};
use time::Date;

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::organization::get_branch;
use crate::ports::costing::{CostStore, SkuCost};
use crate::ports::pricing::{
    ListedPrice, NewPriceChange, NewPriceLine, PriceChange, PriceChangeEdit, PriceChangeFilter,
    PriceChangeLine, PriceChangePage, PriceChangeStep, PriceStore, PricedSku, SaleUnit, SkuPrice,
    SkuPricePage,
};
use crate::ports::settings::{SettingProposal, SettingsStore};
use crate::ports::store::{Branch, OrganizationStore};
use crate::ports::transfers::{BranchCost, TransferStore};
use crate::receiving::day;
use crate::settings::effective_pricing;

/// Cost, markup, margin and stock value at cost (BD-43, provisional): finance and approvers.
pub fn can_read_cost(principal: &Principal) -> bool {
    principal.access.has(Permission::PricingManage)
        || principal.access.has(Permission::PricingApprove)
}

/// Selling prices anywhere: finance, approvers and those who quote.
pub fn can_read_prices(principal: &Principal) -> bool {
    can_read_cost(principal) || principal.access.has(Permission::PriceQuote)
}

fn require_cost(principal: &Principal) -> AppResult<()> {
    if can_read_cost(principal) {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "missing permission pricing.manage or pricing.approve".into(),
        ))
    }
}

/// Prices at `branch` (its timezone) or organization-wide.
pub(crate) async fn require_prices<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
) -> AppResult<()> {
    if let Some(b) = branch {
        // Finance prices every branch; a quoter reads only where they quote.
        if can_read_cost(principal) {
            return Ok(());
        }
        get_branch(store, principal, b).await?;
        return principal.require_at(Permission::PriceQuote, b);
    }
    if can_read_prices(principal) {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "missing permission pricing.quote, pricing.manage or pricing.approve".into(),
        ))
    }
}

/// A site of the organization by id, for pricing: branch names are not restricted, so finance
/// can price any branch. `None` (the organization list) stays `None`.
pub(crate) async fn pricing_branch<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
) -> AppResult<Option<Branch>> {
    match branch {
        None => Ok(None),
        Some(id) => store
            .get_branch(principal.organization_id(), id)
            .await?
            .map(Some)
            .ok_or(AppError::NotFound("branch")),
    }
}

/// Who sells at prices read at `branch`: a branch sells on its own cost; the main warehouse,
/// and the organization list itself, on the company's.
pub(crate) fn seller_at(branch: Option<&Branch>) -> Seller {
    match branch {
        Some(b) if b.kind == BranchKind::Branch => Seller::Branch,
        _ => Seller::Organization,
    }
}

/// `price` of `base_quantity` base units checked by `seller`'s costs: `average` is the
/// company's cost per base unit, `own` the branch's own (ADR 0014), where it keeps one.
pub(crate) fn priced(
    price: Decimal,
    average: Option<Decimal>,
    own: Option<Decimal>,
    base_quantity: i64,
    seller: Seller,
    settings: Option<&PricingSettings>,
) -> PriceCheck {
    let costs = CostBasis::new(seller, pricing::unit_cost(average, base_quantity), settings)
        .with_branch_cost(seller, pricing::unit_cost(own, base_quantity));
    pricing::check(price, costs, settings)
}

/// Each of `branches`' own average costs of `skus`, where it keeps one: what it received by
/// transfer (ADR 0014). Empty without cost access to check against.
pub(crate) async fn own_costs<S: TransferStore>(
    store: &S,
    organization: OrganizationId,
    skus: &[SkuId],
    branches: &[BranchId],
) -> AppResult<Vec<BranchCost>> {
    if skus.is_empty() || branches.is_empty() {
        return Ok(Vec::new());
    }
    store.branch_costs(organization, skus, branches).await
}

/// `branch`'s own average cost of `sku` per base unit, from `own_costs`.
pub(crate) fn own_of(
    costs: &[BranchCost],
    branch: Option<BranchId>,
    sku: SkuId,
) -> Option<Decimal> {
    let branch = branch?;
    costs
        .iter()
        .find(|c| c.branch == branch && c.sku == sku)
        .map(|c| c.average_cost)
}

pub(crate) fn page_limit(limit: Option<u32>) -> AppResult<u32> {
    let limit = limit.unwrap_or(50);
    if (1..=200).contains(&limit) {
        Ok(limit)
    } else {
        Err(AppError::field("limit", "must be between 1 and 200"))
    }
}

pub(crate) async fn priced_sku<S: PriceStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
) -> AppResult<PricedSku> {
    store
        .priced_sku(principal.organization_id(), sku)
        .await?
        .ok_or(AppError::NotFound("SKU"))
}

// ---------------------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------------------

/// A price in force (or scheduled) with what it earns over the cost, when cost is readable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PricedLevel {
    pub price: SkuPrice,
    /// `None` without cost access.
    pub check: Option<PriceCheck>,
}

/// One SKU's prices as of `day`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkuPrices {
    pub sku: PricedSku,
    pub day: Date,
    pub branch: Option<Branch>,
    /// Whose costs the figures are on.
    pub seller: Seller,
    pub units: Vec<SaleUnit>,
    /// `None` without cost access.
    pub cost: Option<SkuCost>,
    /// The approved setting checked against; `None` without cost access or before approval.
    pub settings: Option<(SettingProposal, PricingSettings)>,
    pub in_force: Vec<PricedLevel>,
    pub scheduled: Vec<PricedLevel>,
}

/// The settings in force, or `None` before any approval (reads never refuse for that).
pub(crate) async fn settings_if_any<S: SettingsStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Option<(SettingProposal, PricingSettings)>> {
    match effective_pricing(store, principal.organization_id()).await {
        Ok(s) => Ok(Some(s)),
        Err(AppError::Precondition { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The SKU's prices in force today at `branch` (its own price where it has one, else the
/// organization's) or on the organization list, the ones approved to start later, its sale
/// units, and with cost access its cost and each price's markup, margin and minimum.
pub async fn sku_prices<S>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
    branch: Option<BranchId>,
) -> AppResult<SkuPrices>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    require_prices(store, principal, branch).await?;
    let org = principal.organization_id();
    let site = pricing_branch(store, principal, branch).await?;
    let seller = seller_at(site.as_ref());
    let sku = priced_sku(store, principal, sku).await?;
    let day = store.local_date(org, branch).await?;
    let units = store.sale_units(org, sku.id).await?;
    let (cost, settings) = if can_read_cost(principal) {
        (
            store.sku_cost(org, sku.id).await?,
            settings_if_any(store, principal).await?,
        )
    } else {
        (None, None)
    };
    let (now, later) = store.prices(org, sku.id, day, branch).await?;
    let own_at = match (&cost, seller) {
        (Some(_), Seller::Branch) => {
            let own = own_costs(
                store,
                org,
                &[sku.id],
                &branch.into_iter().collect::<Vec<_>>(),
            )
            .await?;
            own_of(&own, branch, sku.id)
        }
        _ => None,
    };
    let with_check = |p: SkuPrice| {
        let check = cost.as_ref().map(|c| {
            priced(
                p.price,
                c.average_cost,
                own_at,
                p.base_quantity,
                seller,
                settings.as_ref().map(|s| &s.1),
            )
        });
        PricedLevel { price: p, check }
    };
    Ok(SkuPrices {
        in_force: now.into_iter().map(with_check).collect(),
        scheduled: later.into_iter().map(with_check).collect(),
        sku,
        day,
        branch: site,
        seller,
        units,
        cost,
        settings,
    })
}

/// One price in force at one site, from the list it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitePrice {
    pub price: SkuPrice,
    /// `None` without cost access.
    pub check: Option<PriceCheck>,
}

/// What one site sells the SKU at today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitePrices {
    pub branch: Branch,
    pub day: Date,
    pub seller: Seller,
    pub prices: Vec<SitePrice>,
}

/// A SKU's selling prices at every active site the caller can read, main warehouse first:
/// each branch's own price where it has one, else the organization's (BD-44). With cost
/// access each price is checked on the site's costs: the main warehouse on the company's
/// cost, a branch on its branch cost.
pub async fn branch_prices<S>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
) -> AppResult<(PricedSku, Vec<SitePrices>, Option<SkuCost>)>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    require_prices(store, principal, None).await?;
    let org = principal.organization_id();
    let sku = priced_sku(store, principal, sku).await?;
    let cost_access = can_read_cost(principal);
    let (cost, settings) = if cost_access {
        (
            store.sku_cost(org, sku.id).await?,
            settings_if_any(store, principal).await?,
        )
    } else {
        (None, None)
    };
    let average = cost.as_ref().and_then(|c| c.average_cost);
    let all = sites(store, principal).await?;
    let own = if cost_access {
        let ids: Vec<BranchId> = all.iter().map(|b| b.id).collect();
        own_costs(store, org, &[sku.id], &ids).await?
    } else {
        Vec::new()
    };
    let mut out = Vec::new();
    for b in all {
        let day = store.local_date(org, Some(b.id)).await?;
        let (now, _) = store.prices(org, sku.id, day, Some(b.id)).await?;
        let seller = seller_at(Some(&b));
        let prices = now
            .into_iter()
            .map(|p| SitePrice {
                check: cost_access.then(|| {
                    priced(
                        p.price,
                        average,
                        own_of(&own, Some(b.id), sku.id),
                        p.base_quantity,
                        seller,
                        settings.as_ref().map(|s| &s.1),
                    )
                }),
                price: p,
            })
            .collect();
        out.push(SitePrices {
            branch: b,
            day,
            seller,
            prices,
        });
    }
    Ok((sku, out, cost))
}

/// The active sites whose prices the caller reads, main warehouse first, then by code:
/// every site for finance and approvers, the sites they quote at for a quoter.
async fn sites<S: OrganizationStore>(store: &S, principal: &Principal) -> AppResult<Vec<Branch>> {
    let mut all: Vec<Branch> = store
        .list_branches(principal.organization_id())
        .await?
        .into_iter()
        .filter(|b| b.active)
        .filter(|b| {
            can_read_cost(principal) || principal.require_at(Permission::PriceQuote, b.id).is_ok()
        })
        .collect();
    all.sort_by(|a, b| {
        (a.kind != BranchKind::MainWarehouse, &a.code)
            .cmp(&(b.kind != BranchKind::MainWarehouse, &b.code))
    });
    Ok(all)
}

/// Which rows of the price lists screen to show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceListQuery {
    /// One site; `None` for every site the caller reads.
    pub branch: Option<BranchId>,
    pub level: Option<PriceLevel>,
    /// Only rows priced by the branch's own list.
    pub branch_only: bool,
    /// Cost readers only: rows under the branch minimum, or with no cost to check.
    pub below_minimum: bool,
    /// Cost readers only: rows whose margin is under the flag.
    pub margin_flagged: bool,
    pub offset: Option<u32>,
    pub limit: Option<u32>,
}

/// One row of the price lists screen: what one site sells one SKU's unit at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceListRow {
    pub listed: ListedPrice,
    pub branch: Branch,
    /// The organization list's price for the level and unit, when it has one.
    pub organization_price: Option<Decimal>,
    /// `None` without cost access.
    pub check: Option<PriceCheck>,
}

/// Rows in scope before the three filters, for the filter counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PriceListCounts {
    pub branch_prices: usize,
    /// `None` without cost access.
    pub below_minimum: Option<usize>,
    pub margin_flagged: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceListPage {
    pub level: PriceLevel,
    pub day: Date,
    /// Every site the caller reads prices at, main warehouse first: the branch choices.
    pub sites: Vec<Branch>,
    pub settings: Option<(SettingProposal, PricingSettings)>,
    pub rows: Vec<PriceListRow>,
    pub total: usize,
    pub next_offset: Option<u32>,
    pub counts: PriceListCounts,
}

/// The price lists screen: at each site in scope, what each priced SKU and unit sells at at
/// `level` (wholesale by default) today at the main warehouse, from the branch's own list or
/// the organization's. Sorted by stock code, site (main warehouse first) and unit. Built in
/// memory from the prices in force: fine for the catalogue's size (about 1,250 SKUs).
pub async fn price_list<S>(
    store: &S,
    principal: &Principal,
    q: &PriceListQuery,
) -> AppResult<PriceListPage>
where
    S: PriceStore + SettingsStore + OrganizationStore + TransferStore,
{
    let limit = page_limit(q.limit)?;
    let offset = q.offset.unwrap_or(0) as usize;
    let mut all = price_list_rows(store, principal, q).await?;
    let total = all.rows.len();
    let page: Vec<PriceListRow> = all
        .rows
        .drain(..)
        .skip(offset)
        .take(limit as usize)
        .collect();
    let end = offset + page.len();
    Ok(PriceListPage {
        level: all.level,
        day: all.day,
        sites: all.sites,
        settings: all.settings,
        rows: page,
        total,
        next_offset: (end < total).then(|| u32::try_from(end).unwrap_or(u32::MAX)),
        counts: all.counts,
    })
}

/// Every row of the price lists screen that matches `q`, unpaged (`offset` and `limit` are
/// ignored): the screen pages them, an export writes them all.
pub(crate) struct PriceListRows {
    pub level: PriceLevel,
    pub day: Date,
    pub sites: Vec<Branch>,
    pub settings: Option<(SettingProposal, PricingSettings)>,
    pub rows: Vec<PriceListRow>,
    pub counts: PriceListCounts,
}

pub(crate) async fn price_list_rows<S>(
    store: &S,
    principal: &Principal,
    q: &PriceListQuery,
) -> AppResult<PriceListRows>
where
    S: PriceStore + SettingsStore + OrganizationStore + TransferStore,
{
    require_prices(store, principal, q.branch).await?;
    let cost_access = can_read_cost(principal);
    if !cost_access && (q.below_minimum || q.margin_flagged) {
        return Err(AppError::Forbidden(
            "filtering by cost needs pricing.manage or pricing.approve".into(),
        ));
    }
    let org = principal.organization_id();
    let level = q.level.unwrap_or(PriceLevel::Wholesale);
    let readable = sites(store, principal).await?;
    let mut sites = readable.clone();
    if let Some(b) = q.branch {
        sites.retain(|s| s.id == b);
        if sites.is_empty() {
            return Err(AppError::NotFound("branch"));
        }
    }
    let settings = if cost_access {
        settings_if_any(store, principal).await?
    } else {
        None
    };
    let day = store.local_date(org, None).await?;
    let listed = store.listed_prices(org, level, day).await?;
    let organization = |sku: SkuId, unit: &str| {
        listed
            .iter()
            .find(|l| l.branch_id.is_none() && l.sku_id == sku && l.unit_code == unit)
    };
    // Every SKU and unit priced on any list, in stock code order.
    let mut keys: Vec<(&ListedPrice, &str)> = Vec::new();
    for l in &listed {
        if !keys
            .iter()
            .any(|(k, u)| k.sku_id == l.sku_id && *u == l.unit_code)
        {
            keys.push((l, l.unit_code.as_str()));
        }
    }
    keys.sort_by(|(a, ua), (b, ub)| {
        (a.stock_code.to_string(), a.base_quantity, *ua).cmp(&(
            b.stock_code.to_string(),
            b.base_quantity,
            *ub,
        ))
    });
    let own_cost = if cost_access {
        let skus: Vec<SkuId> = keys
            .iter()
            .map(|(k, _)| k.sku_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let branches: Vec<BranchId> = sites
            .iter()
            .filter(|b| b.kind == BranchKind::Branch)
            .map(|b| b.id)
            .collect();
        own_costs(store, org, &skus, &branches).await?
    } else {
        Vec::new()
    };
    let mut rows = Vec::new();
    for (key, unit) in keys {
        let org_price = organization(key.sku_id, unit);
        for site in &sites {
            let own = (site.kind == BranchKind::Branch)
                .then(|| {
                    listed.iter().find(|l| {
                        l.branch_id == Some(site.id)
                            && l.sku_id == key.sku_id
                            && l.unit_code == unit
                    })
                })
                .flatten();
            let Some(price) = own.or(org_price) else {
                continue;
            };
            let check = cost_access.then(|| {
                priced(
                    price.price,
                    price.average_cost,
                    own_of(&own_cost, Some(site.id), key.sku_id),
                    price.base_quantity,
                    seller_at(Some(site)),
                    settings.as_ref().map(|s| &s.1),
                )
            });
            rows.push(PriceListRow {
                listed: price.clone(),
                branch: site.clone(),
                organization_price: org_price.map(|p| p.price),
                check,
            });
        }
    }
    let counts = PriceListCounts {
        branch_prices: rows.iter().filter(|r| r.listed.branch_id.is_some()).count(),
        below_minimum: cost_access.then(|| {
            rows.iter()
                .filter(|r| r.check.is_some_and(|c| c.needs_override()))
                .count()
        }),
        margin_flagged: cost_access.then(|| {
            rows.iter()
                .filter(|r| r.check.is_some_and(|c| c.margin_flagged == Some(true)))
                .count()
        }),
    };
    rows.retain(|r| {
        (!q.branch_only || r.listed.branch_id.is_some())
            && (!q.below_minimum || r.check.is_some_and(|c| c.needs_override()))
            && (!q.margin_flagged || r.check.is_some_and(|c| c.margin_flagged == Some(true)))
    });
    Ok(PriceListRows {
        level,
        day,
        sites: readable,
        settings,
        rows,
        counts,
    })
}

/// Every price the SKU has had or will have on one list (the organization's, or `branch`'s
/// own), latest effective date first.
#[allow(clippy::too_many_arguments)]
pub async fn price_history<S: PriceStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
    branch: Option<BranchId>,
    level: Option<PriceLevel>,
    unit_code: Option<&str>,
    before: Option<SkuPriceId>,
    limit: Option<u32>,
) -> AppResult<SkuPricePage> {
    require_prices(store, principal, None).await?;
    let limit = page_limit(limit)?;
    pricing_branch(store, principal, branch).await?;
    let sku = priced_sku(store, principal, sku).await?;
    store
        .price_history(
            principal.organization_id(),
            sku.id,
            branch,
            level,
            unit_code.map(str::trim).filter(|u| !u.is_empty()),
            before,
            limit,
        )
        .await
}

/// One line of a change as the approver sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineView {
    pub line: PriceChangeLine,
    /// The SKU the line prices.
    pub sku: PricedSku,
    /// Its weighted-average cost per base unit today; `None` before its first costed receipt.
    pub average_cost: Option<Decimal>,
    /// The price in force today for the level and unit: at a branch its own price where it
    /// has one, else the organization's (`current.branch_id` tells which).
    pub current: Option<SkuPrice>,
    pub change_percent: Option<Decimal>,
    /// The current price against the latest cost.
    pub now: Option<PriceCheck>,
    /// The new price against the latest cost.
    pub new: PriceCheck,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceChangeView {
    pub change: PriceChange,
    /// Whose costs the figures are on: the branch's, or the company's for the organization
    /// list and an agreement at the main warehouse.
    pub seller: Seller,
    /// The branch whose own list it changes, or the site of the agreement it prices; `None`
    /// for the organization list.
    pub branch: Option<Branch>,
    /// The one SKU of a request made from its page; `None` for an imported, multi-product
    /// request (each line names its SKU).
    pub sku: Option<PricedSku>,
    pub cost: Option<SkuCost>,
    /// How many products the lines price.
    pub product_count: usize,
    /// `None` before any pricing setting is approved.
    pub settings: Option<(SettingProposal, PricingSettings)>,
    /// Today at the branch, or at the main warehouse for the organization list: what
    /// "current" means.
    pub today: Date,
    pub lines: Vec<LineView>,
    /// Approving it now needs `override_below_minimum` (with the latest cost and settings).
    pub needs_override: Option<bool>,
}

async fn view<S>(
    store: &S,
    principal: &Principal,
    change: PriceChange,
) -> AppResult<PriceChangeView>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    let org = principal.organization_id();
    // The site selling at these prices: a branch's own list, or an agreement's site.
    let site = change
        .branch_id
        .or(change.agreement.as_ref().map(|a| a.branch_id));
    let branch = pricing_branch(store, principal, site).await?;
    let seller = seller_at(branch.as_ref());
    let settings = settings_if_any(store, principal).await?;
    let today = store.local_date(org, site).await?;
    // An agreement's lines are compared with the agreement's own prices today.
    let agreed = match &change.agreement {
        Some(a) => store.agreement_prices(org, a.id, today).await?,
        None => Vec::new(),
    };
    let s = settings.as_ref().map(|s| &s.1);
    // Each SKU the request prices, read once: its name, cost and prices in force today.
    let mut ids: BTreeSet<SkuId> = change.lines.iter().map(|l| l.sku_id).collect();
    ids.extend(change.sku_id);
    let mut skus: Vec<(PricedSku, Option<SkuCost>, Vec<SkuPrice>)> = Vec::new();
    for id in ids {
        let sku = priced_sku(store, principal, id).await?;
        let cost = store.sku_cost(org, id).await?;
        let current = if change.agreement.is_some() {
            agreed
                .iter()
                .filter(|(s, _)| *s == id)
                .map(|(_, p)| p.clone())
                .collect()
        } else {
            store.prices(org, id, today, change.branch_id).await?.0
        };
        skus.push((sku, cost, current));
    }
    let own = match seller {
        Seller::Branch => {
            let ids: Vec<SkuId> = skus.iter().map(|(s, ..)| s.id).collect();
            let at: Vec<BranchId> = site.into_iter().collect();
            own_costs(store, org, &ids, &at).await?
        }
        Seller::Organization => Vec::new(),
    };
    let own_at = |sku: SkuId| own_of(&own, site, sku);
    let product_count = skus
        .iter()
        .map(|(s, ..)| s.product_id)
        .collect::<BTreeSet<_>>()
        .len();
    let mut lines: Vec<LineView> = Vec::with_capacity(change.lines.len());
    for l in &change.lines {
        let (sku, cost, current) = skus
            .iter()
            .find(|(s, ..)| s.id == l.sku_id)
            .ok_or_else(|| AppError::internal("a price change line's SKU was not read"))?;
        let average = cost.as_ref().and_then(|c| c.average_cost);
        let current = current
            .iter()
            .find(|p| {
                (change.agreement.is_some() || p.level == l.level) && p.unit_code == l.unit_code
            })
            .cloned();
        lines.push(LineView {
            change_percent: pricing::change_percent(l.price, current.as_ref().map(|c| c.price)),
            now: current
                .as_ref()
                .map(|c| priced(c.price, average, own_at(sku.id), l.base_quantity, seller, s)),
            new: priced(l.price, average, own_at(sku.id), l.base_quantity, seller, s),
            current,
            sku: sku.clone(),
            average_cost: average,
            line: l.clone(),
        });
    }
    let (sku, cost) = match change.sku_id {
        Some(id) => skus
            .iter()
            .find(|(s, ..)| s.id == id)
            .map(|(s, c, _)| (Some(s.clone()), c.clone()))
            .unwrap_or_default(),
        None => (None, None),
    };
    let needs_override = settings
        .is_some()
        .then(|| lines.iter().any(|l| l.new.needs_override()));
    Ok(PriceChangeView {
        change,
        seller,
        branch,
        sku,
        cost,
        product_count,
        settings,
        today,
        lines,
        needs_override,
    })
}

pub async fn get_change<S>(
    store: &S,
    principal: &Principal,
    id: PriceChangeId,
) -> AppResult<PriceChangeView>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    require_cost(principal)?;
    let change = store
        .get_change(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("price change"))?;
    view(store, principal, change).await
}

/// Change requests, newest first, with each SKU named.
pub async fn list_changes<S: PriceStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    filter: &PriceChangeFilter,
    before: Option<PriceChangeId>,
    limit: Option<u32>,
) -> AppResult<(PriceChangePage, Vec<PricedSku>, Date)> {
    require_cost(principal)?;
    let limit = page_limit(limit)?;
    if let Some(b) = filter.branch {
        pricing_branch(store, principal, Some(b)).await?;
    }
    // Today at the main warehouse: what "approved, in force" is judged against.
    let today = store.local_date(principal.organization_id(), None).await?;
    let page = store
        .list_changes(principal.organization_id(), filter, before, limit)
        .await?;
    let ids: BTreeSet<SkuId> = page.items.iter().filter_map(|c| c.sku_id).collect();
    let mut skus = Vec::with_capacity(ids.len());
    for id in ids {
        skus.push(priced_sku(store, principal, id).await?);
    }
    Ok((page, skus, today))
}

// ---------------------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------------------

/// A price as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceLineInput {
    pub level: PriceLevel,
    pub unit_code: String,
    pub price: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceChangeInput {
    pub sku: SkuId,
    /// A branch's own list; `None` for the organization list.
    pub branch: Option<BranchId>,
    pub effective_from: String,
    pub reason: Option<String>,
    pub lines: Vec<PriceLineInput>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceChangePatch {
    pub effective_from: Option<String>,
    pub reason: Option<String>,
    pub lines: Option<Vec<PriceLineInput>>,
}

pub(crate) fn push(
    errors: &mut Vec<FieldError>,
    field: impl Into<String>,
    message: impl Into<String>,
) {
    errors.push(FieldError {
        field: field.into(),
        message: message.into(),
    });
}

pub(crate) fn effective_date(raw: &str, today: Date, errors: &mut Vec<FieldError>) -> Option<Date> {
    let Some(date) = day(raw) else {
        push(
            errors,
            "effective_from",
            "must be a date such as 2027-01-01",
        );
        return None;
    };
    pricing::effective_from("effective_from", date, today)
        .map_err(|e| push(errors, e.field, e.message))
        .ok()
}

/// Every line checked: 1-20, one per level and unit, a unit the SKU is sold in, a price in
/// whole cents rounded by the setting.
fn price_lines(
    sku: SkuId,
    input: &[PriceLineInput],
    units: &[SaleUnit],
    settings: &PricingSettings,
    errors: &mut Vec<FieldError>,
) -> Vec<NewPriceLine> {
    if input.is_empty() || input.len() > MAX_LINES {
        push(
            errors,
            "lines",
            format!("a price change sets 1-{MAX_LINES} prices"),
        );
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (i, line) in input.iter().enumerate() {
        let unit_code = line.unit_code.trim().to_lowercase();
        let unit = units.iter().find(|u| u.unit_code == unit_code);
        if unit.is_none() {
            let sold: Vec<&str> = units.iter().map(|u| u.unit_code.as_str()).collect();
            push(
                errors,
                format!("lines[{i}].unit_code"),
                if sold.is_empty() {
                    "the SKU has no approved unit it is sold in".to_owned()
                } else {
                    format!("must be a unit the SKU is sold in: {}", sold.join(", "))
                },
            );
        }
        if !seen.insert((line.level, unit_code.clone())) {
            push(
                errors,
                format!("lines[{i}]"),
                "sets the same level and unit twice",
            );
        }
        let price = pricing::price(&format!("lines[{i}].price"), &line.price, settings.rounding)
            .map_err(|e| push(errors, e.field, e.message))
            .ok();
        if let (Some(unit), Some((typed, rounded))) = (unit, price) {
            out.push(NewPriceLine {
                sku,
                level: line.level,
                unit_code,
                sku_uom_id: unit.sku_uom_id,
                base_quantity: unit.base_quantity,
                requested_price: typed,
                price: rounded,
            });
        }
    }
    out
}

/// The lines that set a price already in force on `effective_from` for their level and
/// unit: approving them would change nothing and only repeat the history.
fn unchanged<'a>(
    in_force: &[(SkuId, SkuPrice)],
    lines: impl IntoIterator<Item = Keyed<'a>>,
) -> Vec<(usize, Decimal)> {
    lines
        .into_iter()
        .filter(|(_, sku, level, unit, price)| {
            in_force.iter().any(|(s, p)| {
                s == sku && p.level == *level && p.unit_code == *unit && p.price == *price
            })
        })
        .map(|(i, _, _, _, price)| (i, price))
        .collect()
}

/// A line as the unchanged check reads it: its index, SKU, level, unit and price.
pub(crate) type Keyed<'a> = (usize, SkuId, PriceLevel, &'a str, Decimal);

pub(crate) fn keyed(lines: &[NewPriceLine]) -> impl Iterator<Item = Keyed<'_>> + Clone {
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| (i, l.sku, l.level, l.unit_code.as_str(), l.price))
}

fn keyed_lines(lines: &[PriceChangeLine]) -> impl Iterator<Item = Keyed<'_>> + Clone {
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| (i, l.sku_id, l.level, l.unit_code.as_str(), l.price))
}

/// The prices in force on `day` on `branch`'s list (its own, else the organization's) for
/// every SKU the lines name.
pub(crate) async fn in_force_for<S: PriceStore>(
    store: &S,
    org: OrganizationId,
    skus: impl IntoIterator<Item = SkuId>,
    day: Date,
    branch: Option<BranchId>,
    agreement: Option<(PriceListId, PriceLevel)>,
) -> AppResult<Vec<(SkuId, SkuPrice)>> {
    // An agreement's prices hold whatever the level: read as the lines' level.
    if let Some((list, level)) = agreement {
        let skus: BTreeSet<SkuId> = skus.into_iter().collect();
        return Ok(store
            .agreement_prices(org, list, day)
            .await?
            .into_iter()
            .filter(|(s, _)| skus.contains(s))
            .map(|(s, p)| (s, SkuPrice { level, ..p }))
            .collect());
    }
    let mut out = Vec::new();
    for sku in skus.into_iter().collect::<BTreeSet<_>>() {
        let (in_force, _) = store.prices(org, sku, day, branch).await?;
        out.extend(in_force.into_iter().map(|p| (sku, p)));
    }
    Ok(out)
}

/// A field error per line that changes nothing (see [`unchanged`]).
/// At a branch, a line equal to the organization price it would inherit changes nothing too.
pub(crate) async fn refuse_unchanged<'a, S: PriceStore>(
    store: &S,
    org: OrganizationId,
    branch: Option<BranchId>,
    agreement: Option<PriceListId>,
    effective_from: Date,
    lines: impl IntoIterator<Item = Keyed<'a>> + Clone,
    errors: &mut Vec<FieldError>,
) -> AppResult<()> {
    let skus = lines.clone().into_iter().map(|(_, s, ..)| s);
    let level = lines.clone().into_iter().next().map(|(_, _, l, ..)| l);
    let agreement = agreement.zip(level);
    let in_force = in_force_for(store, org, skus, effective_from, branch, agreement).await?;
    for (i, price) in unchanged(&in_force, lines) {
        push(
            errors,
            format!("lines[{i}].price"),
            format!("{price} is already the price from {effective_from}; leave this line out"),
        );
    }
    Ok(())
}

/// An approved SKU only: a draft or inactive SKU takes no prices.
pub(crate) fn require_priceable(sku: &PricedSku) -> AppResult<()> {
    if sku.status == CatalogueStatus::Approved {
        Ok(())
    } else {
        Err(AppError::InvalidState(format!(
            "SKU {} is {}; only an approved SKU is priced",
            sku.stock_code, sku.status
        )))
    }
}

/// Drafts a price change. Requires `pricing.manage`, an approved pricing setting and an
/// `Idempotency-Key`.
pub async fn create_change<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &PriceChangeInput,
) -> AppResult<PriceChangeView>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    principal.require(Permission::PricingManage)?;
    let org = principal.organization_id();
    list_branch(store, principal, input.branch).await?;
    let sku = priced_sku(store, principal, input.sku).await?;
    require_priceable(&sku)?;
    let (_, settings) = effective_pricing(store, org).await?;
    let today = store.latest_local_date(org).await?;
    let units = store.sale_units(org, sku.id).await?;
    let mut errors = Vec::new();
    let effective_from = effective_date(&input.effective_from, today, &mut errors);
    let reason = comment("reason", input.reason.as_deref())
        .map_err(|e| push(&mut errors, e.field, e.message))
        .ok();
    let lines = price_lines(sku.id, &input.lines, &units, &settings, &mut errors);
    if let Some(day) = effective_from {
        refuse_unchanged(
            store,
            org,
            input.branch,
            None,
            day,
            keyed(&lines),
            &mut errors,
        )
        .await?;
    }
    let (Some(effective_from), Some(reason), true) = (effective_from, reason, errors.is_empty())
    else {
        return Err(AppError::Validation(errors));
    };
    let change = store
        .create_change(
            &principal.command(request_id, Some(idempotency)),
            &NewPriceChange {
                sku: Some(sku.id),
                branch: input.branch,
                agreement: None,
                effective_from,
                reason,
                lines,
            },
        )
        .await?;
    view(store, principal, change).await
}

/// The branch whose own list a request changes: a branch, active; never the main warehouse.
async fn list_branch<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
) -> AppResult<Option<Branch>> {
    let branch = pricing_branch(store, principal, branch).await?;
    if let Some(b) = &branch {
        if b.kind != BranchKind::Branch {
            return Err(AppError::field(
                "branch_id",
                "the main warehouse sells from the organization list: leave branch_id out to \
                 change it",
            ));
        }
        if !b.active {
            return Err(AppError::field("branch_id", "the branch is inactive"));
        }
    }
    Ok(branch)
}

/// One price of a multi-product request: a SKU, a level, a unit and the price.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListLineInput {
    pub sku: SkuId,
    pub level: PriceLevel,
    pub unit_code: String,
    pub price: String,
}

/// A request that sets many products' prices on one list (an imported file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListChangeInput {
    /// A branch's own list; `None` for the organization list.
    pub branch: Option<BranchId>,
    pub effective_from: String,
    pub reason: Option<String>,
    pub lines: Vec<ListLineInput>,
}

/// Drafts one multi-product price change on one list (BD-45, plan Q5): every line checked
/// as on a product's page (an approved SKU, a unit it is sold in, a price in whole cents,
/// one per SKU, level and unit, not already the price), up to 5,000 lines. Errors name
/// `lines[i]`. Requires `pricing.manage`, an approved pricing setting and an
/// `Idempotency-Key`.
pub async fn create_list_change<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &ListChangeInput,
) -> AppResult<PriceChangeView>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    principal.require(Permission::PricingManage)?;
    let org = principal.organization_id();
    list_branch(store, principal, input.branch).await?;
    let (_, settings) = effective_pricing(store, org).await?;
    let today = store.latest_local_date(org).await?;
    let mut errors = Vec::new();
    let effective_from = effective_date(&input.effective_from, today, &mut errors);
    let reason = comment("reason", input.reason.as_deref())
        .map_err(|e| push(&mut errors, e.field, e.message))
        .ok();
    if input.lines.is_empty() || input.lines.len() > MAX_IMPORT_LINES {
        return Err(AppError::field(
            "lines",
            format!("an imported price change sets 1-{MAX_IMPORT_LINES} prices"),
        ));
    }
    let mut lines = Vec::with_capacity(input.lines.len());
    let mut seen = BTreeSet::new();
    let mut units_of: Vec<(SkuId, Option<Vec<SaleUnit>>)> = Vec::new();
    for (i, line) in input.lines.iter().enumerate() {
        if !units_of.iter().any(|(s, _)| *s == line.sku) {
            let units = match priced_sku(store, principal, line.sku).await {
                Ok(sku) if sku.status == CatalogueStatus::Approved => {
                    Some(store.sale_units(org, line.sku).await?)
                }
                Ok(_) | Err(AppError::NotFound(_)) => None,
                Err(e) => return Err(e),
            };
            units_of.push((line.sku, units));
        }
        let Some((_, Some(units))) = units_of.iter().find(|(s, _)| *s == line.sku) else {
            push(
                &mut errors,
                format!("lines[{i}].sku_id"),
                "is not an approved SKU of this organization",
            );
            continue;
        };
        let unit_code = line.unit_code.trim().to_lowercase();
        let Some(unit) = units.iter().find(|u| u.unit_code == unit_code) else {
            push(
                &mut errors,
                format!("lines[{i}].unit_code"),
                "must be a unit the SKU is sold in",
            );
            continue;
        };
        if !seen.insert((line.sku, line.level, unit_code.clone())) {
            push(
                &mut errors,
                format!("lines[{i}]"),
                "sets the same SKU, level and unit twice",
            );
            continue;
        }
        match pricing::price(&format!("lines[{i}].price"), &line.price, settings.rounding) {
            Ok((typed, rounded)) => lines.push(NewPriceLine {
                sku: line.sku,
                level: line.level,
                unit_code,
                sku_uom_id: unit.sku_uom_id,
                base_quantity: unit.base_quantity,
                requested_price: typed,
                price: rounded,
            }),
            Err(e) => push(&mut errors, e.field, e.message),
        }
    }
    if let (Some(day), true) = (effective_from, errors.is_empty()) {
        refuse_unchanged(
            store,
            org,
            input.branch,
            None,
            day,
            keyed(&lines),
            &mut errors,
        )
        .await?;
    }
    let (Some(effective_from), Some(reason), true) = (effective_from, reason, errors.is_empty())
    else {
        return Err(AppError::Validation(errors));
    };
    let change = store
        .create_change(
            &principal.command(request_id, Some(idempotency)),
            &NewPriceChange {
                sku: None,
                branch: input.branch,
                agreement: None,
                effective_from,
                reason,
                lines,
            },
        )
        .await?;
    view(store, principal, change).await
}

/// Edits a draft. Requires `pricing.manage`; the editor can no longer approve it.
pub async fn update_change<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: PriceChangeId,
    expected_version: i32,
    patch: &PriceChangePatch,
) -> AppResult<PriceChangeView>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    principal.require(Permission::PricingManage)?;
    let org = principal.organization_id();
    let before = store
        .get_change(org, id)
        .await?
        .ok_or(AppError::NotFound("price change"))?;
    let (_, settings) = effective_pricing(store, org).await?;
    let today = store.latest_local_date(org).await?;
    let mut errors = Vec::new();
    let effective_from = patch
        .effective_from
        .as_deref()
        .and_then(|raw| effective_date(raw, today, &mut errors));
    // An agreement request stays inside the agreement's period; its first request starts it
    // (review 2026-12-08: a moved first date left the customer on list prices).
    if let (Some(day), Some(a)) = (effective_from, &before.agreement) {
        let priced = store
            .get_agreement(org, a.id)
            .await?
            .is_some_and(|g| g.priced_lines > 0);
        let start = a.valid_from.max(today);
        if !priced && day != start && start <= a.valid_to {
            push(
                &mut errors,
                "effective_from",
                format!(
                    "the first request of agreement AG-{:04} takes effect when it starts, {start}",
                    a.number
                ),
            );
        } else if day < a.valid_from || day > a.valid_to {
            push(
                &mut errors,
                "effective_from",
                format!(
                    "must be within the agreement's period, {} to {}",
                    a.valid_from, a.valid_to
                ),
            );
        }
    }
    let reason = patch.reason.as_deref().and_then(|r| {
        comment("reason", Some(r))
            .map_err(|e| push(&mut errors, e.field, e.message))
            .ok()
    });
    let lines = match (&patch.lines, before.sku_id) {
        (Some(input), Some(sku)) => {
            let units = store.sale_units(org, sku).await?;
            Some(price_lines(sku, input, &units, &settings, &mut errors))
        }
        (Some(_), None) => {
            push(
                &mut errors,
                "lines",
                if before.agreement.is_some() {
                    "the prices of an agreement request are set when it is made; withdraw \
                     this one and propose them again"
                } else {
                    "the prices of an imported request change by importing a corrected file; \
                     withdraw this one"
                },
            );
            None
        }
        (None, _) => None,
    };
    if errors.is_empty() && (effective_from.is_some() || lines.is_some()) {
        let day = effective_from.unwrap_or(before.effective_from);
        match &lines {
            Some(new) => {
                refuse_unchanged(
                    store,
                    org,
                    before.branch_id,
                    None,
                    day,
                    keyed(new),
                    &mut errors,
                )
                .await?;
            }
            None => {
                let old = keyed_lines(&before.lines);
                let agreement = before.agreement.as_ref().map(|a| a.id);
                refuse_unchanged(
                    store,
                    org,
                    before.branch_id,
                    agreement,
                    day,
                    old,
                    &mut errors,
                )
                .await?;
            }
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    if effective_from.is_none() && reason.is_none() && lines.is_none() {
        return Err(AppError::field("body", "no changes supplied"));
    }
    let change = store
        .update_change(
            &principal.command(request_id, None),
            id,
            expected_version,
            &PriceChangeEdit {
                effective_from,
                reason,
                lines,
            },
        )
        .await?;
    view(store, principal, change).await
}

/// Submits, approves, rejects or withdraws a change at `expected_version`. Submit and
/// withdraw need `pricing.manage`; approve and reject `pricing.approve`. A reject, and an
/// approval that overrides the minimum markup, need a comment.
#[allow(clippy::too_many_arguments)]
pub async fn step_change<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: PriceChangeId,
    expected_version: i32,
    action: ProposalAction,
    note: Option<&str>,
    override_below_minimum: bool,
) -> AppResult<PriceChangeView>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    principal.require(if action.is_decision() {
        Permission::PricingApprove
    } else {
        Permission::PricingManage
    })?;
    let org = principal.organization_id();
    let current = store
        .get_change(org, id)
        .await?
        .ok_or(AppError::NotFound("price change"))?;
    if override_below_minimum && action != ProposalAction::Approve {
        return Err(AppError::field(
            "override_below_minimum",
            "is only given when approving",
        ));
    }
    let note = if action == ProposalAction::Reject || override_below_minimum {
        Some(comment("comment", note)?)
    } else {
        optional_comment("comment", note)?
    };
    if action == ProposalAction::Approve {
        // Checked again under lock by the store; this gives the clear error first.
        effective_pricing(store, org).await?;
    }
    if matches!(action, ProposalAction::Submit | ProposalAction::Approve) {
        // Another change may have been approved since this one was drafted.
        let skus = current.lines.iter().map(|l| l.sku_id);
        let agreement = current
            .agreement
            .as_ref()
            .zip(current.lines.first())
            .map(|(a, l)| (a.id, l.level));
        let in_force = in_force_for(
            store,
            org,
            skus,
            current.effective_from,
            current.branch_id,
            agreement,
        )
        .await?;
        let same = unchanged(&in_force, keyed_lines(&current.lines));
        if !same.is_empty() {
            return Err(AppError::InvalidState(format!(
                "price change {} sets {} of its prices to what is already in force from {}; {}",
                current.number,
                same.len(),
                current.effective_from,
                if action == ProposalAction::Approve {
                    "reject it"
                } else {
                    "edit or withdraw it"
                },
            )));
        }
    }
    let change = store
        .step_change(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            &PriceChangeStep {
                action,
                comment: note,
                override_below_minimum,
            },
        )
        .await?;
    view(store, principal, change).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use medina_domain::settings::{MarkupBasis, PriceRounding};
    use medina_domain::shared::ids::SkuUomId;

    fn settings() -> PricingSettings {
        PricingSettings {
            markup_basis: MarkupBasis::Markup,
            min_markup_main_to_branch: Decimal::from(2),
            min_markup_branch_selling: Decimal::from(10),
            margin_flag_below: Decimal::from(15),
            rounding: PriceRounding::HalfUpWholeShilling,
        }
    }

    fn unit(code: &str, base: i64) -> SaleUnit {
        SaleUnit {
            unit_code: code.into(),
            unit_name: code.into(),
            sku_uom_id: SkuUomId::new(),
            base_quantity: base,
        }
    }

    fn line(level: PriceLevel, unit: &str, price: &str) -> PriceLineInput {
        PriceLineInput {
            level,
            unit_code: unit.into(),
            price: price.into(),
        }
    }

    #[test]
    fn lines_name_every_wrong_field_and_round_prices() {
        let units = [unit("box", 100), unit("strip", 10)];
        let mut errors = Vec::new();
        let out = price_lines(
            SkuId::new(),
            &[
                line(PriceLevel::Wholesale, "Box", "335.50"),
                line(PriceLevel::Retail, "tablet", "4"),
                line(PriceLevel::Wholesale, "box", "1.001"),
            ],
            &units,
            &settings(),
            &mut errors,
        );
        let fields: Vec<_> = errors.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, ["lines[1].unit_code", "lines[2]", "lines[2].price"]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].price.to_string(), "336.00");
        assert_eq!(out[0].requested_price.to_string(), "335.50");
        assert_eq!(out[0].base_quantity, 100);

        let mut errors = Vec::new();
        price_lines(SkuId::new(), &[], &units, &settings(), &mut errors);
        assert_eq!(errors[0].field, "lines");
    }

    fn in_force(level: PriceLevel, unit: &str, price: i64) -> SkuPrice {
        SkuPrice {
            id: SkuPriceId::new(),
            branch_id: None,
            level,
            unit_code: unit.into(),
            base_quantity: 10,
            price: Decimal::from(price),
            effective_from: Date::from_calendar_date(2026, time::Month::December, 1).expect("date"),
            price_change_id: PriceChangeId::new(),
            price_change_number: 1,
            approved_by: medina_domain::shared::ids::UserId::new(),
            approved_at: time::OffsetDateTime::UNIX_EPOCH,
            agreement_number: None,
        }
    }

    #[test]
    fn only_a_line_repeating_the_price_in_force_is_unchanged() {
        let (sku, other) = (SkuId::new(), SkuId::new());
        let now = [
            (sku, in_force(PriceLevel::Wholesale, "strip", 135)),
            (sku, in_force(PriceLevel::Retail, "strip", 165)),
        ];
        let lines = [
            (0, sku, PriceLevel::Wholesale, "strip", Decimal::from(135)), // same
            (1, sku, PriceLevel::Retail, "strip", Decimal::from(170)),    // a real change
            (2, sku, PriceLevel::Retail, "box", Decimal::from(165)),      // other unit
            (3, sku, PriceLevel::Wholesale, "box", Decimal::from(135)),   // no price yet
            (4, other, PriceLevel::Wholesale, "strip", Decimal::from(135)), // another SKU
        ];
        assert_eq!(unchanged(&now, lines), vec![(0, Decimal::from(135))]);
        assert!(
            unchanged(&[], lines).is_empty(),
            "nothing in force: all new"
        );
    }
}
