//! Customer price agreements (plan `sales-customers` phase 3; BD-47, BD-52).
//!
//! - An agreement (AG-0001) is one customer's prices at one selling site for a period. It is
//!   a price list of kind `customer`; its prices move only through price change requests on
//!   that list, so drafting, submitting, approving (by a second person), the minimum check
//!   with its override and the audit are those of [`crate::pricing`].
//! - The minimum is the selling site's: a branch's on its branch cost, the main warehouse's on
//!   the company cost (as the organization list).
//! - An agreement price applies whatever the customer's price level. Each line records the
//!   customer's level when proposed, for the record only.
//! - What a customer pays at a site on a day: their agreement price there (in its period),
//!   else the site's own list at their level, else the organization list at their level.
//! - Agreements are read with `pricing.manage`, `pricing.approve` or `pricing.quote` (a quoter
//!   sees the sites they quote at). Cost, minimum and margin need `pricing.manage` or
//!   `pricing.approve` (BD-43). `pricing.manage` drafts agreements and amendments.

use std::collections::BTreeSet;

use medina_domain::catalogue::lifecycle::CatalogueStatus;
use medina_domain::identity::Permission;
use medina_domain::pricing::{self, MAX_IMPORT_LINES, PriceCheck, PriceLevel, Seller};
use medina_domain::settings::{PricingSettings, ProposalStatus, comment};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, CustomerId, PriceListId, SkuId};
use time::Date;

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::costing::CostStore;
use crate::ports::customers::{Customer, CustomerStore};
use crate::ports::pricing::{
    Agreement, AgreementFilter, CustomerPrice, NewAgreement, NewPriceChange, NewPriceLine,
    PriceChange, PriceChangeFilter, PriceChangeLine, PriceStore, PricedSku, SaleUnit, SkuPrice,
};
use crate::ports::settings::SettingsStore;
use crate::ports::store::{Branch, OrganizationStore};
use crate::ports::transfers::TransferStore;
use crate::pricing::{
    PriceChangeView, can_read_cost, can_read_prices, keyed, own_costs, own_of, priced, priced_sku,
    pricing_branch, push, refuse_unchanged, require_prices, seller_at, settings_if_any,
};
use crate::receiving::day;
use crate::settings::effective_pricing;

/// Where an agreement stands on a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgreementStatus {
    /// Never approved; its first request is a draft.
    Draft,
    /// Never approved; its first request is submitted.
    AwaitingApproval,
    /// Approved; its period has not started.
    Scheduled,
    Active,
    /// Its period has ended.
    Expired,
    /// Its every request was rejected or withdrawn: it holds no prices and no period.
    NotApproved,
}

impl AgreementStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Scheduled => "scheduled",
            Self::Active => "active",
            Self::Expired => "expired",
            Self::NotApproved => "not_approved",
        }
    }
}

/// The status of `a` on `today` (at its site).
pub fn status_of(a: &Agreement, today: Date) -> AgreementStatus {
    let r = &a.reference;
    if a.priced_lines == 0 {
        return match a.open_change {
            Some((_, _, ProposalStatus::Draft, _)) => AgreementStatus::Draft,
            Some(_) => AgreementStatus::AwaitingApproval,
            None => AgreementStatus::NotApproved,
        };
    }
    if today > r.valid_to {
        AgreementStatus::Expired
    } else if today < r.valid_from {
        AgreementStatus::Scheduled
    } else {
        AgreementStatus::Active
    }
}

/// An agreement in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgreementSummary {
    pub agreement: Agreement,
    pub branch: Branch,
    pub status: AgreementStatus,
    /// Today at its site.
    pub today: Date,
    /// SKU and unit pairs it prices; for one never approved, those its open request proposes.
    pub line_count: i64,
    /// An approved agreement with a request open (an amendment).
    pub open_amendment: bool,
}

fn summary(agreement: Agreement, branch: Branch, today: Date) -> AgreementSummary {
    let status = status_of(&agreement, today);
    let open_lines = agreement.open_change.map_or(0, |(.., n)| n);
    AgreementSummary {
        line_count: if agreement.priced_lines > 0 {
            agreement.priced_lines
        } else {
            open_lines
        },
        open_amendment: agreement.priced_lines > 0 && agreement.open_change.is_some(),
        status,
        today,
        branch,
        agreement,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgreementQuery {
    pub customer: Option<CustomerId>,
    pub branch: Option<BranchId>,
    pub status: Option<AgreementStatus>,
    /// Approved agreements whose period ends within this many days (still running).
    pub ending_within_days: Option<i64>,
}

/// Who may read agreements at `site`: finance and approvers anywhere, a quoter where they
/// quote.
fn reads_at(principal: &Principal, site: BranchId) -> bool {
    can_read_cost(principal) || principal.require_at(Permission::PriceQuote, site).is_ok()
}

fn require_read(principal: &Principal) -> AppResult<()> {
    if can_read_prices(principal) {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "missing permission pricing.quote, pricing.manage or pricing.approve".into(),
        ))
    }
}

async fn branch_of<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    id: BranchId,
) -> AppResult<Branch> {
    pricing_branch(store, principal, Some(id))
        .await?
        .ok_or(AppError::NotFound("branch"))
}

/// Agreements, newest number first, each with its status today at its site.
pub async fn list_agreements<S>(
    store: &S,
    principal: &Principal,
    query: &AgreementQuery,
) -> AppResult<Vec<AgreementSummary>>
where
    S: PriceStore + OrganizationStore,
{
    require_read(principal)?;
    if query
        .ending_within_days
        .is_some_and(|days| !(0..=366).contains(&days))
    {
        return Err(AppError::field(
            "ending_within_days",
            "must be between 0 and 366",
        ));
    }
    let org = principal.organization_id();
    let branches = store.list_branches(org).await?;
    // Narrowed in the query (review 2026-12-08: filtering after a bounded read dropped older
    // matches). Each site's today is no later than the latest local date, so these bounds
    // keep every match; the exact status is checked per site below.
    let latest = store.latest_local_date(org).await?;
    let sites = (!can_read_cost(principal)).then(|| {
        branches
            .iter()
            .filter(|b| reads_at(principal, b.id))
            .map(|b| b.id)
            .collect::<Vec<_>>()
    });
    let found = store
        .list_agreements(
            org,
            &AgreementFilter {
                customer: query.customer,
                branch: query.branch,
                sites,
                ends_by: query
                    .ending_within_days
                    .map(|days| latest + time::Duration::days(days)),
                ended_before: (query.status == Some(AgreementStatus::Expired)).then_some(latest),
            },
        )
        .await?;
    let mut out = Vec::with_capacity(found.len());
    for a in found {
        let site = a.reference.branch_id;
        if !reads_at(principal, site) {
            continue;
        }
        let Some(branch) = branches.iter().find(|b| b.id == site).cloned() else {
            continue;
        };
        let today = store.local_date(org, Some(site)).await?;
        let s = summary(a, branch, today);
        if query.status.is_some_and(|st| st != s.status) {
            continue;
        }
        if let Some(days) = query.ending_within_days {
            let ends = s.agreement.reference.valid_to;
            let running = matches!(
                s.status,
                AgreementStatus::Active | AgreementStatus::Scheduled
            );
            if !running || ends > today + time::Duration::days(days) {
                continue;
            }
        }
        out.push(s);
    }
    Ok(out)
}

/// A price of the agreement in force, against the site's list price at the customer's level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgreementLine {
    pub sku: PricedSku,
    pub price: SkuPrice,
    /// What the customer would pay without the agreement: the site's price at their level
    /// for the unit (its own list, else the organization's).
    pub list_price: Option<SkuPrice>,
    /// Against the site's cost; `None` without cost access.
    pub figures: Option<PriceCheck>,
}

/// A line its open request proposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingLine {
    pub sku: PricedSku,
    pub line: PriceChangeLine,
    pub list_price: Option<SkuPrice>,
    pub figures: Option<PriceCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgreementView {
    pub summary: AgreementSummary,
    /// The day its prices are read on: today, kept within the period.
    pub as_of: Date,
    pub lines: Vec<AgreementLine>,
    /// The request open on it (the first one, or an amendment); `None` without one.
    pub open_change: Option<PriceChange>,
    pub pending: Vec<PendingLine>,
    /// Every request made on it, newest first (up to 50).
    pub changes: Vec<PriceChange>,
}

/// What prices at `site` and their figures are read against.
struct SiteCosts {
    seller: Seller,
    settings: Option<PricingSettings>,
    own: Vec<crate::ports::transfers::BranchCost>,
}

async fn site_costs<S>(
    store: &S,
    principal: &Principal,
    branch: &Branch,
    skus: &[SkuId],
) -> AppResult<Option<SiteCosts>>
where
    S: SettingsStore + TransferStore,
{
    if !can_read_cost(principal) {
        return Ok(None);
    }
    let seller = seller_at(Some(branch));
    let own = match seller {
        Seller::Branch => own_costs(store, principal.organization_id(), skus, &[branch.id]).await?,
        Seller::Organization => Vec::new(),
    };
    Ok(Some(SiteCosts {
        seller,
        settings: settings_if_any(store, principal).await?.map(|s| s.1),
        own,
    }))
}

async fn figures<S: CostStore>(
    store: &S,
    principal: &Principal,
    costs: Option<&SiteCosts>,
    site: BranchId,
    sku: SkuId,
    price: Decimal,
    base_quantity: i64,
) -> AppResult<Option<PriceCheck>> {
    let Some(c) = costs else {
        return Ok(None);
    };
    let average = store
        .sku_cost(principal.organization_id(), sku)
        .await?
        .and_then(|c| c.average_cost);
    Ok(Some(priced(
        price,
        average,
        own_of(&c.own, Some(site), sku),
        base_quantity,
        c.seller,
        c.settings.as_ref(),
    )))
}

/// The site's price at `level` for the unit: its own list where it has one (a branch), else
/// the organization's.
async fn list_price<S: PriceStore>(
    store: &S,
    principal: &Principal,
    branch: &Branch,
    sku: SkuId,
    level: PriceLevel,
    unit_code: &str,
    day: Date,
) -> AppResult<Option<SkuPrice>> {
    let own = (seller_at(Some(branch)) == Seller::Branch).then_some(branch.id);
    let (now, _) = store
        .prices(principal.organization_id(), sku, day, own)
        .await?;
    Ok(now
        .into_iter()
        .find(|p| p.level == level && p.unit_code == unit_code))
}

pub async fn get_agreement<S>(
    store: &S,
    principal: &Principal,
    id: PriceListId,
) -> AppResult<AgreementView>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    require_read(principal)?;
    let org = principal.organization_id();
    let agreement = store
        .get_agreement(org, id)
        .await?
        .ok_or(AppError::NotFound("price agreement"))?;
    let site = agreement.reference.branch_id;
    if !reads_at(principal, site) {
        return Err(AppError::NotFound("price agreement"));
    }
    let branch = branch_of(store, principal, site).await?;
    let today = store.local_date(org, Some(site)).await?;
    let r = agreement.reference.clone();
    let as_of = today.clamp(r.valid_from, r.valid_to);
    let level = agreement.customer_level;
    let open_change = match agreement.open_change {
        Some((change, ..)) => store.get_change(org, change).await?,
        None => None,
    };
    let in_force = store.agreement_prices(org, id, as_of).await?;
    let mut ids: BTreeSet<SkuId> = in_force.iter().map(|(s, _)| *s).collect();
    if let Some(c) = &open_change {
        ids.extend(c.lines.iter().map(|l| l.sku_id));
    }
    let ids: Vec<SkuId> = ids.into_iter().collect();
    let costs = site_costs(store, principal, &branch, &ids).await?;
    let mut skus: Vec<PricedSku> = Vec::with_capacity(ids.len());
    for sku in &ids {
        skus.push(priced_sku(store, principal, *sku).await?);
    }
    let sku_of = |id: SkuId| {
        skus.iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or_else(|| AppError::internal("an agreement's SKU was not read"))
    };
    let mut lines = Vec::with_capacity(in_force.len());
    for (sku, price) in in_force {
        lines.push(AgreementLine {
            list_price: list_price(
                store,
                principal,
                &branch,
                sku,
                level,
                &price.unit_code,
                as_of,
            )
            .await?,
            figures: figures(
                store,
                principal,
                costs.as_ref(),
                site,
                sku,
                price.price,
                price.base_quantity,
            )
            .await?,
            sku: sku_of(sku)?,
            price,
        });
    }
    let mut pending = Vec::new();
    if let Some(c) = &open_change {
        let day = c.effective_from.clamp(r.valid_from, r.valid_to);
        for l in &c.lines {
            pending.push(PendingLine {
                list_price: list_price(
                    store,
                    principal,
                    &branch,
                    l.sku_id,
                    level,
                    &l.unit_code,
                    day,
                )
                .await?,
                figures: figures(
                    store,
                    principal,
                    costs.as_ref(),
                    site,
                    l.sku_id,
                    l.price,
                    l.base_quantity,
                )
                .await?,
                sku: sku_of(l.sku_id)?,
                line: l.clone(),
            });
        }
    }
    let changes = if can_read_cost(principal) {
        store
            .list_changes(
                org,
                &PriceChangeFilter {
                    agreement: Some(id),
                    ..Default::default()
                },
                None,
                50,
            )
            .await?
            .items
    } else {
        Vec::new()
    };
    Ok(AgreementView {
        summary: summary(agreement, branch, today),
        as_of,
        lines,
        // Requests are finance's (BD-43): a quoter sees the agreed prices only.
        open_change: open_change.filter(|_| can_read_cost(principal)),
        pending: if can_read_cost(principal) {
            pending
        } else {
            Vec::new()
        },
        changes,
    })
}

/// One agreed price as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgreementLineInput {
    pub sku: SkuId,
    pub unit_code: String,
    pub price: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgreementInput {
    pub customer: CustomerId,
    /// The selling site; any active site, the main warehouse included.
    pub branch: BranchId,
    pub valid_from: String,
    pub valid_to: String,
    pub reason: Option<String>,
    pub lines: Vec<AgreementLineInput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmendmentInput {
    pub effective_from: String,
    pub reason: Option<String>,
    pub lines: Vec<AgreementLineInput>,
}

fn date_field(raw: &str, field: &str, errors: &mut Vec<FieldError>) -> Option<Date> {
    let parsed = day(raw);
    if parsed.is_none() {
        push(errors, field, "must be a date such as 2027-01-01");
    }
    parsed
}

/// Every line checked: an approved SKU, a unit it is sold in, a price in whole cents rounded
/// by the setting, one per SKU and unit; at the customer's level.
async fn agreement_lines<S: PriceStore>(
    store: &S,
    principal: &Principal,
    input: &[AgreementLineInput],
    level: PriceLevel,
    settings: &PricingSettings,
    errors: &mut Vec<FieldError>,
) -> AppResult<Vec<NewPriceLine>> {
    if input.is_empty() || input.len() > MAX_IMPORT_LINES {
        push(
            errors,
            "lines",
            format!("an agreement sets 1-{MAX_IMPORT_LINES} prices"),
        );
        return Ok(Vec::new());
    }
    let org = principal.organization_id();
    let mut units_of: Vec<(SkuId, Option<Vec<SaleUnit>>)> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(input.len());
    for (i, line) in input.iter().enumerate() {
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
                errors,
                format!("lines[{i}].sku_id"),
                "is not an approved SKU of this organization",
            );
            continue;
        };
        let unit_code = line.unit_code.trim().to_lowercase();
        let Some(unit) = units.iter().find(|u| u.unit_code == unit_code) else {
            let sold: Vec<&str> = units.iter().map(|u| u.unit_code.as_str()).collect();
            push(
                errors,
                format!("lines[{i}].unit_code"),
                format!("must be a unit the SKU is sold in: {}", sold.join(", ")),
            );
            continue;
        };
        if !seen.insert((line.sku, unit_code.clone())) {
            push(
                errors,
                format!("lines[{i}]"),
                "sets the same SKU and unit twice",
            );
            continue;
        }
        match pricing::price(&format!("lines[{i}].price"), &line.price, settings.rounding) {
            Ok((typed, rounded)) => out.push(NewPriceLine {
                sku: line.sku,
                level,
                unit_code,
                sku_uom_id: unit.sku_uom_id,
                base_quantity: unit.base_quantity,
                requested_price: typed,
                price: rounded,
            }),
            Err(e) => push(errors, e.field, e.message),
        }
    }
    Ok(out)
}

async fn customer_of<S: CustomerStore>(
    store: &S,
    principal: &Principal,
    id: CustomerId,
) -> AppResult<Customer> {
    store
        .get_customer(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("customer"))
}

/// Drafts a new agreement and its first request, effective from `valid_from`. Requires
/// `pricing.manage`, an approved pricing setting and an `Idempotency-Key`. Submitting and
/// approving the request are [`crate::pricing::step_change`].
pub async fn create_agreement<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &AgreementInput,
) -> AppResult<PriceChangeView>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore + CustomerStore,
{
    principal.require(Permission::PricingManage)?;
    let org = principal.organization_id();
    let customer = customer_of(store, principal, input.customer).await?;
    let branch = pricing_branch(store, principal, Some(input.branch))
        .await?
        .ok_or(AppError::NotFound("branch"))?;
    let (_, settings) = effective_pricing(store, org).await?;
    let today = store.latest_local_date(org).await?;
    let mut errors = Vec::new();
    if !branch.active {
        push(&mut errors, "branch_id", "the site is inactive");
    }
    let valid_from = date_field(&input.valid_from, "valid_from", &mut errors).and_then(|d| {
        pricing::effective_from("valid_from", d, today)
            .map_err(|e| push(&mut errors, e.field, e.message))
            .ok()
    });
    let valid_to = date_field(&input.valid_to, "valid_to", &mut errors);
    if let (Some(from), Some(to)) = (valid_from, valid_to)
        && to < from
    {
        push(&mut errors, "valid_to", "must be on or after valid_from");
    }
    let reason = comment("reason", input.reason.as_deref())
        .map_err(|e| push(&mut errors, e.field, e.message))
        .ok();
    let lines = agreement_lines(
        store,
        principal,
        &input.lines,
        customer.price_level,
        &settings,
        &mut errors,
    )
    .await?;
    let (Some(valid_from), Some(valid_to), Some(reason), true) =
        (valid_from, valid_to, reason, errors.is_empty())
    else {
        return Err(AppError::Validation(errors));
    };
    let change = store
        .create_agreement(
            &principal.command(request_id, Some(idempotency)),
            &NewAgreement {
                customer: customer.id,
                branch: branch.id,
                valid_from,
                valid_to,
                change: NewPriceChange {
                    sku: None,
                    branch: None,
                    agreement: None,
                    effective_from: valid_from,
                    reason,
                    lines,
                },
            },
        )
        .await?;
    crate::pricing::get_change(store, principal, change.id).await
}

/// Drafts an amendment: new prices on the agreement from `effective_from` (today or later,
/// within its period). One request at a time; an expired agreement is not amended. Requires
/// `pricing.manage`, an approved pricing setting and an `Idempotency-Key`.
pub async fn amend_agreement<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: PriceListId,
    input: &AmendmentInput,
) -> AppResult<PriceChangeView>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore + CustomerStore,
{
    principal.require(Permission::PricingManage)?;
    let org = principal.organization_id();
    let agreement = store
        .get_agreement(org, id)
        .await?
        .ok_or(AppError::NotFound("price agreement"))?;
    let r = &agreement.reference;
    let site_today = store.local_date(org, Some(r.branch_id)).await?;
    if status_of(&agreement, site_today) == AgreementStatus::Expired {
        return Err(AppError::InvalidState(format!(
            "agreement AG-{:04} ended on {}; draft a new agreement",
            r.number, r.valid_to
        )));
    }
    if let Some((_, number, ..)) = agreement.open_change {
        return Err(AppError::InvalidState(format!(
            "agreement AG-{:04} already has request {number} open; decide or withdraw it first",
            r.number
        )));
    }
    let customer = customer_of(store, principal, r.customer_id).await?;
    let (_, settings) = effective_pricing(store, org).await?;
    let today = store.latest_local_date(org).await?;
    let mut errors = Vec::new();
    let effective_from =
        date_field(&input.effective_from, "effective_from", &mut errors).and_then(|d| {
            pricing::effective_from("effective_from", d, today)
                .map_err(|e| push(&mut errors, e.field, e.message))
                .ok()
        });
    if let Some(d) = effective_from
        && (d < r.valid_from || d > r.valid_to)
    {
        push(
            &mut errors,
            "effective_from",
            format!(
                "must be within the agreement's period, {} to {}",
                r.valid_from, r.valid_to
            ),
        );
    }
    let reason = comment("reason", input.reason.as_deref())
        .map_err(|e| push(&mut errors, e.field, e.message))
        .ok();
    let lines = agreement_lines(
        store,
        principal,
        &input.lines,
        customer.price_level,
        &settings,
        &mut errors,
    )
    .await?;
    if let (Some(day), true) = (effective_from, errors.is_empty()) {
        refuse_unchanged(store, org, None, Some(id), day, keyed(&lines), &mut errors).await?;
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
                branch: None,
                agreement: Some(id),
                effective_from,
                reason,
                lines,
            },
        )
        .await?;
    crate::pricing::get_change(store, principal, change.id).await
}

/// What a customer pays for one SKU at a site on a day, per sale unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerPrices {
    pub customer: Customer,
    pub branch: Branch,
    pub sku: PricedSku,
    pub day: Date,
    /// Every unit the SKU is sold in, smallest first, with its price (`None` when no list
    /// prices it at the customer's level).
    pub units: Vec<(SaleUnit, Option<CustomerPrice>)>,
}

/// Requires `customers.read` (any branch) and prices at the site (`pricing.quote` there, or
/// `pricing.manage` / `pricing.approve`). `day` defaults to today at the site.
pub async fn customer_prices<S>(
    store: &S,
    principal: &Principal,
    customer: CustomerId,
    sku: SkuId,
    branch: BranchId,
    on: Option<&str>,
) -> AppResult<CustomerPrices>
where
    S: PriceStore + OrganizationStore + CustomerStore,
{
    principal.require_somewhere(Permission::CustomersRead)?;
    require_prices(store, principal, Some(branch)).await?;
    let org = principal.organization_id();
    let customer = customer_of(store, principal, customer).await?;
    let branch = branch_of(store, principal, branch).await?;
    let sku = priced_sku(store, principal, sku).await?;
    let day = match on {
        Some(raw) => {
            day(raw).ok_or_else(|| AppError::field("date", "must be a date such as 2027-01-01"))?
        }
        None => store.local_date(org, Some(branch.id)).await?,
    };
    let units = store.sale_units(org, sku.id).await?;
    let prices = store
        .customer_prices(
            org,
            customer.id,
            customer.price_level,
            branch.id,
            sku.id,
            day,
        )
        .await?;
    let units = units
        .into_iter()
        .map(|u| {
            let p = prices
                .iter()
                .find(|p| p.price.unit_code == u.unit_code)
                .cloned();
            (u, p)
        })
        .collect();
    Ok(CustomerPrices {
        customer,
        branch,
        sku,
        day,
        units,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::pricing::AgreementRef;
    use medina_domain::shared::ids::{PriceChangeId, UserId};
    use time::Month;

    fn date(d: u8, m: Month, y: i32) -> Date {
        Date::from_calendar_date(y, m, d).expect("date")
    }

    fn agreement(priced: i64, open: Option<ProposalStatus>) -> Agreement {
        Agreement {
            reference: AgreementRef {
                id: PriceListId::new(),
                number: 3,
                customer_id: CustomerId::new(),
                customer_code: "CUS-00118".into(),
                customer_name: "Coast Care Pharmacy".into(),
                branch_id: BranchId::new(),
                valid_from: date(1, Month::December, 2026),
                valid_to: date(31, Month::March, 2027),
            },
            customer_level: PriceLevel::Wholesale,
            created_by: UserId::new(),
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            updated_at: time::OffsetDateTime::UNIX_EPOCH,
            priced_lines: priced,
            open_change: open.map(|s| (PriceChangeId::new(), 12, s, 2)),
        }
    }

    #[test]
    fn an_agreement_is_draft_until_approved_then_follows_its_period() {
        let today = date(7, Month::December, 2026);
        let s = |a: &Agreement, d: Date| status_of(a, d);
        assert_eq!(
            s(&agreement(0, Some(ProposalStatus::Draft)), today),
            AgreementStatus::Draft
        );
        assert_eq!(
            s(&agreement(0, Some(ProposalStatus::Submitted)), today),
            AgreementStatus::AwaitingApproval
        );
        assert_eq!(s(&agreement(0, None), today), AgreementStatus::NotApproved);
        let approved = agreement(2, None);
        assert_eq!(s(&approved, today), AgreementStatus::Active);
        assert_eq!(
            s(&approved, date(30, Month::November, 2026)),
            AgreementStatus::Scheduled
        );
        assert_eq!(
            s(&approved, date(31, Month::March, 2027)),
            AgreementStatus::Active
        );
        assert_eq!(
            s(&approved, date(1, Month::April, 2027)),
            AgreementStatus::Expired
        );
    }

    #[test]
    fn an_open_request_on_an_approved_agreement_is_an_amendment() {
        let today = date(7, Month::December, 2026);
        let branch = Branch {
            id: BranchId::new(),
            code: "BR-A".into(),
            name: "Mombasa".into(),
            kind: medina_domain::organization::BranchKind::Branch,
            timezone: "Africa/Nairobi".into(),
            active: true,
            version: 1,
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            updated_at: time::OffsetDateTime::UNIX_EPOCH,
        };
        let amended = summary(
            agreement(1, Some(ProposalStatus::Submitted)),
            branch.clone(),
            today,
        );
        assert!(amended.open_amendment);
        assert_eq!(amended.status, AgreementStatus::Active);
        assert_eq!(amended.line_count, 1);
        let first = summary(agreement(0, Some(ProposalStatus::Draft)), branch, today);
        assert!(!first.open_amendment);
        assert_eq!(first.line_count, 2, "the lines its first request proposes");
    }
}
