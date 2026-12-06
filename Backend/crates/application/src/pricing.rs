//! Selling prices and price change requests (products module phase 2; BD-04, BD-42, BD-43).
//!
//! - Prices are read with `pricing.manage`, `pricing.approve` or `pricing.quote` (at the
//!   branch asked for). Cost, markup, margin and stock value are finance's: they need
//!   `pricing.manage` or `pricing.approve` (BD-43), and are null for everyone else.
//! - A change request covers one SKU: one or more prices (level and sale unit), an effective
//!   date (today or later at every branch) and a reason. Finance drafts, edits, submits and
//!   withdraws it (`pricing.manage`); someone else with `pricing.approve` approves or
//!   rejects it, never a person who drafted, edited or submitted it (`SELF_APPROVAL`).
//! - Prices are rounded by the approved pricing setting when proposed; without an approved
//!   setting nothing is proposed or approved (`PRICING_SETTINGS_NOT_APPROVED`).
//! - At approval each price is checked against the weighted-average cost at that moment: a
//!   price under cost × (1 + minimum markup), or with no cost to check, needs
//!   `override_below_minimum` and a comment, both recorded. A margin under the flag is shown,
//!   never refused.

use std::collections::BTreeSet;

use medina_domain::catalogue::lifecycle::CatalogueStatus;
use medina_domain::identity::Permission;
use medina_domain::pricing::{self, MAX_LINES, PriceCheck, PriceLevel};
use medina_domain::settings::{PricingSettings, ProposalAction, comment, optional_comment};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, OrganizationId, PriceChangeId, SkuId, SkuPriceId};
use time::Date;

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::organization::get_branch;
use crate::ports::costing::{CostStore, SkuCost};
use crate::ports::pricing::{
    NewPriceChange, NewPriceLine, PriceChange, PriceChangeEdit, PriceChangeFilter, PriceChangeLine,
    PriceChangePage, PriceChangeStep, PriceStore, PricedSku, SaleUnit, SkuPrice, SkuPricePage,
};
use crate::ports::settings::{SettingProposal, SettingsStore};
use crate::ports::store::OrganizationStore;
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
async fn require_prices<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
) -> AppResult<()> {
    if let Some(b) = branch {
        get_branch(store, principal, b).await?;
        if can_read_cost(principal) {
            return Ok(());
        }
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

fn page_limit(limit: Option<u32>) -> AppResult<u32> {
    let limit = limit.unwrap_or(50);
    if (1..=200).contains(&limit) {
        Ok(limit)
    } else {
        Err(AppError::field("limit", "must be between 1 and 200"))
    }
}

async fn priced_sku<S: PriceStore>(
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
    pub branch: Option<BranchId>,
    pub units: Vec<SaleUnit>,
    /// `None` without cost access.
    pub cost: Option<SkuCost>,
    /// The approved setting checked against; `None` without cost access or before approval.
    pub settings: Option<(SettingProposal, PricingSettings)>,
    pub in_force: Vec<PricedLevel>,
    pub scheduled: Vec<PricedLevel>,
}

/// The settings in force, or `None` before any approval (reads never refuse for that).
async fn settings_if_any<S: SettingsStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Option<(SettingProposal, PricingSettings)>> {
    match effective_pricing(store, principal.organization_id()).await {
        Ok(s) => Ok(Some(s)),
        Err(AppError::Precondition { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The SKU's prices in force today at `branch` (or the main warehouse), the ones approved to
/// start later, its sale units, and with cost access its cost and each price's markup,
/// margin and minimum.
pub async fn sku_prices<S>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
    branch: Option<BranchId>,
) -> AppResult<SkuPrices>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore,
{
    require_prices(store, principal, branch).await?;
    let org = principal.organization_id();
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
    let (now, later) = store.prices(org, sku.id, day).await?;
    let with_check = |p: SkuPrice| {
        let check = cost.as_ref().map(|c| {
            pricing::check(
                p.price,
                c.average_cost,
                p.base_quantity,
                p.level,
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
        branch,
        units,
        cost,
        settings,
    })
}

/// Every price the SKU has had or will have, latest effective date first.
pub async fn price_history<S: PriceStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
    level: Option<PriceLevel>,
    unit_code: Option<&str>,
    before: Option<SkuPriceId>,
    limit: Option<u32>,
) -> AppResult<SkuPricePage> {
    require_prices(store, principal, None).await?;
    let limit = page_limit(limit)?;
    let sku = priced_sku(store, principal, sku).await?;
    store
        .price_history(
            principal.organization_id(),
            sku.id,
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
    /// The price in force today for the level and unit.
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
    pub sku: PricedSku,
    pub cost: Option<SkuCost>,
    /// `None` before any pricing setting is approved.
    pub settings: Option<(SettingProposal, PricingSettings)>,
    /// Today at the main warehouse: what "current" means.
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
    S: PriceStore + CostStore + SettingsStore,
{
    let org = principal.organization_id();
    let sku = priced_sku(store, principal, change.sku_id).await?;
    let cost = store.sku_cost(org, sku.id).await?;
    let settings = settings_if_any(store, principal).await?;
    let today = store.local_date(org, None).await?;
    let (current, _) = store.prices(org, sku.id, today).await?;
    let average = cost.as_ref().and_then(|c| c.average_cost);
    let s = settings.as_ref().map(|s| &s.1);
    let lines: Vec<LineView> = change
        .lines
        .iter()
        .map(|l| {
            let current = current
                .iter()
                .find(|p| p.level == l.level && p.unit_code == l.unit_code)
                .cloned();
            LineView {
                change_percent: pricing::change_percent(l.price, current.as_ref().map(|c| c.price)),
                now: current
                    .as_ref()
                    .map(|c| pricing::check(c.price, average, l.base_quantity, l.level, s)),
                new: pricing::check(l.price, average, l.base_quantity, l.level, s),
                current,
                line: l.clone(),
            }
        })
        .collect();
    let needs_override = settings
        .is_some()
        .then(|| lines.iter().any(|l| l.new.needs_override()));
    Ok(PriceChangeView {
        change,
        sku,
        cost,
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
    S: PriceStore + CostStore + SettingsStore,
{
    require_cost(principal)?;
    let change = store
        .get_change(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("price change"))?;
    view(store, principal, change).await
}

/// Change requests, newest first, with each SKU named.
pub async fn list_changes<S: PriceStore>(
    store: &S,
    principal: &Principal,
    filter: &PriceChangeFilter,
    before: Option<PriceChangeId>,
    limit: Option<u32>,
) -> AppResult<(PriceChangePage, Vec<PricedSku>, Date)> {
    require_cost(principal)?;
    let limit = page_limit(limit)?;
    // Today at the main warehouse: what "approved, in force" is judged against.
    let today = store.local_date(principal.organization_id(), None).await?;
    let page = store
        .list_changes(principal.organization_id(), filter, before, limit)
        .await?;
    let ids: BTreeSet<SkuId> = page.items.iter().map(|c| c.sku_id).collect();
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

fn push(errors: &mut Vec<FieldError>, field: impl Into<String>, message: impl Into<String>) {
    errors.push(FieldError {
        field: field.into(),
        message: message.into(),
    });
}

fn effective_date(raw: &str, today: Date, errors: &mut Vec<FieldError>) -> Option<Date> {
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
    in_force: &[SkuPrice],
    lines: impl IntoIterator<Item = (usize, PriceLevel, &'a str, Decimal)>,
) -> Vec<(usize, Decimal)> {
    lines
        .into_iter()
        .filter(|(_, level, unit, price)| {
            in_force
                .iter()
                .any(|p| p.level == *level && p.unit_code == *unit && p.price == *price)
        })
        .map(|(i, _, _, price)| (i, price))
        .collect()
}

/// A field error per line that changes nothing (see [`unchanged`]).
async fn refuse_unchanged<'a, S: PriceStore>(
    store: &S,
    org: OrganizationId,
    sku: SkuId,
    effective_from: Date,
    lines: impl IntoIterator<Item = (usize, PriceLevel, &'a str, Decimal)>,
    errors: &mut Vec<FieldError>,
) -> AppResult<()> {
    let (in_force, _) = store.prices(org, sku, effective_from).await?;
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
fn require_priceable(sku: &PricedSku) -> AppResult<()> {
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
    S: PriceStore + CostStore + SettingsStore,
{
    principal.require(Permission::PricingManage)?;
    let org = principal.organization_id();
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
    let lines = price_lines(&input.lines, &units, &settings, &mut errors);
    if let Some(day) = effective_from {
        let keyed = lines.iter().enumerate();
        refuse_unchanged(
            store,
            org,
            sku.id,
            day,
            keyed.map(|(i, l)| (i, l.level, l.unit_code.as_str(), l.price)),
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
                sku: sku.id,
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
    S: PriceStore + CostStore + SettingsStore,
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
    let reason = patch.reason.as_deref().and_then(|r| {
        comment("reason", Some(r))
            .map_err(|e| push(&mut errors, e.field, e.message))
            .ok()
    });
    let lines = match &patch.lines {
        Some(input) => {
            let units = store.sale_units(org, before.sku_id).await?;
            Some(price_lines(input, &units, &settings, &mut errors))
        }
        None => None,
    };
    if errors.is_empty() && (effective_from.is_some() || lines.is_some()) {
        let day = effective_from.unwrap_or(before.effective_from);
        match &lines {
            Some(new) => {
                let keyed = new.iter().enumerate();
                let keyed = keyed.map(|(i, l)| (i, l.level, l.unit_code.as_str(), l.price));
                refuse_unchanged(store, org, before.sku_id, day, keyed, &mut errors).await?;
            }
            None => {
                let keyed = before.lines.iter().enumerate();
                let keyed = keyed.map(|(i, l)| (i, l.level, l.unit_code.as_str(), l.price));
                refuse_unchanged(store, org, before.sku_id, day, keyed, &mut errors).await?;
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
    S: PriceStore + CostStore + SettingsStore,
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
        let (in_force, _) = store
            .prices(org, current.sku_id, current.effective_from)
            .await?;
        let keyed = current.lines.iter().enumerate();
        let same = unchanged(
            &in_force,
            keyed.map(|(i, l)| (i, l.level, l.unit_code.as_str(), l.price)),
        );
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
        price_lines(&[], &units, &settings(), &mut errors);
        assert_eq!(errors[0].field, "lines");
    }

    fn in_force(level: PriceLevel, unit: &str, price: i64) -> SkuPrice {
        SkuPrice {
            id: SkuPriceId::new(),
            level,
            unit_code: unit.into(),
            base_quantity: 10,
            price: Decimal::from(price),
            effective_from: Date::from_calendar_date(2026, time::Month::December, 1).expect("date"),
            price_change_id: PriceChangeId::new(),
            price_change_number: 1,
            approved_by: medina_domain::shared::ids::UserId::new(),
            approved_at: time::OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn only_a_line_repeating_the_price_in_force_is_unchanged() {
        let now = [
            in_force(PriceLevel::Wholesale, "strip", 135),
            in_force(PriceLevel::Retail, "strip", 165),
        ];
        let lines = [
            (0, PriceLevel::Wholesale, "strip", Decimal::from(135)), // same
            (1, PriceLevel::Retail, "strip", Decimal::from(170)),    // a real change
            (2, PriceLevel::Retail, "box", Decimal::from(165)),      // other unit
            (3, PriceLevel::Wholesale, "box", Decimal::from(135)),   // no price yet
        ];
        assert_eq!(unchanged(&now, lines), vec![(0, Decimal::from(135))]);
        assert!(
            unchanged(&[], lines).is_empty(),
            "nothing in force: all new"
        );
    }
}
