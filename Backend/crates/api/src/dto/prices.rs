//! Selling prices and price change requests (BD-04, BD-42, BD-43). Every amount is a
//! string: prices and minimums in KES excluding VAT with 2 places, costs per unit with 6,
//! percentages with 2 (computed exactly, rounded half up only for showing).

use medina_application::ports::names::Names;
use medina_application::ports::pricing::{PriceChange, PriceChangeLine, SaleUnit, SkuPrice};
use medina_application::pricing::{LineView, PriceChangeView, PricedLevel, SkuPrices};
use medina_domain::pricing::{PriceCheck, PriceLevel};
use medina_domain::shared::amount::Decimal;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::pricing::{PricingValuesDto, ProposalStatusDto, SkuCostDto};

fn money(d: Decimal) -> String {
    format!("{d:.2}")
}

fn cost(d: Decimal) -> String {
    format!("{d:.6}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriceLevelDto {
    Wholesale,
    Retail,
}

impl From<PriceLevelDto> for PriceLevel {
    fn from(l: PriceLevelDto) -> Self {
        match l {
            PriceLevelDto::Wholesale => Self::Wholesale,
            PriceLevelDto::Retail => Self::Retail,
        }
    }
}

impl From<PriceLevel> for PriceLevelDto {
    fn from(l: PriceLevel) -> Self {
        match l {
            PriceLevel::Wholesale => Self::Wholesale,
            PriceLevel::Retail => Self::Retail,
        }
    }
}

/// A price against the weighted-average cost of its unit (BD-04). Cost readers only.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceFiguresDto {
    /// Cost of one of the unit: average cost per base unit × base units, 6 places; null
    /// before the SKU's first costed receipt.
    #[schema(example = "248.000000")]
    pub unit_cost: Option<String>,
    /// `(price − cost) ÷ cost`, percent.
    #[schema(example = "29.03")]
    pub markup_percent: Option<String>,
    /// Gross margin `(price − cost) ÷ price`, percent.
    #[schema(example = "22.50")]
    pub margin_percent: Option<String>,
    /// cost × (1 + the minimum markup) up to the cent; null without a cost or approved
    /// settings.
    #[schema(example = "272.80")]
    pub minimum_price: Option<String>,
    /// Under `minimum_price`; null when it cannot be checked.
    pub below_minimum: Option<bool>,
    /// The margin is under the setting's `margin_flag_below` (shown, never refused).
    pub margin_flagged: Option<bool>,
}

impl From<PriceCheck> for PriceFiguresDto {
    fn from(c: PriceCheck) -> Self {
        Self {
            unit_cost: c.unit_cost.map(cost),
            markup_percent: c.markup_percent.map(money),
            margin_percent: c.margin_percent.map(money),
            minimum_price: c.minimum_price.map(money),
            below_minimum: c.below_minimum,
            margin_flagged: c.margin_flagged,
        }
    }
}

/// A price of the organization's list.
#[derive(Debug, Serialize, ToSchema)]
pub struct SkuPriceDto {
    pub id: Uuid,
    pub level: PriceLevelDto,
    #[schema(example = "box")]
    pub unit_code: String,
    /// Base units in one of `unit_code`.
    pub base_quantity: i64,
    /// KES excluding VAT.
    #[schema(example = "320.00")]
    pub price: String,
    /// In force from this date at each branch's local date.
    pub effective_from: String,
    pub price_change_id: Uuid,
    pub price_change_number: i32,
    pub approved_by: Uuid,
    pub approved_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub approved_at: OffsetDateTime,
    /// Null without `pricing.manage` or `pricing.approve`, and on history pages.
    pub figures: Option<PriceFiguresDto>,
}

impl SkuPriceDto {
    pub fn new(p: SkuPrice, figures: Option<PriceCheck>, names: &Names) -> Self {
        Self {
            id: p.id.as_uuid(),
            level: p.level.into(),
            unit_code: p.unit_code,
            base_quantity: p.base_quantity,
            price: money(p.price),
            effective_from: p.effective_from.to_string(),
            price_change_id: p.price_change_id.as_uuid(),
            price_change_number: p.price_change_number,
            approved_by_name: names.user(p.approved_by),
            approved_by: p.approved_by.as_uuid(),
            approved_at: p.approved_at,
            figures: figures.map(Into::into),
        }
    }

    fn priced(p: PricedLevel, names: &Names) -> Self {
        Self::new(p.price, p.check, names)
    }
}

/// A unit the SKU is sold in (approved, `can_sell`).
#[derive(Debug, Serialize, ToSchema)]
pub struct SaleUnitDto {
    pub unit_code: String,
    pub unit_name: String,
    pub base_quantity: i64,
    /// Average cost × base units, 6 places; null without cost access or a cost.
    pub unit_cost: Option<String>,
}

/// A SKU's prices as of a day.
#[derive(Debug, Serialize, ToSchema)]
pub struct SkuPricesDto {
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub product_id: Uuid,
    pub product_label: String,
    /// The day read: today at `branch_id`, or at the main warehouse without one.
    pub as_of: String,
    pub branch_id: Option<Uuid>,
    /// Weighted-average cost (BD-07); null without `pricing.manage` or `pricing.approve`.
    pub cost: Option<SkuCostDto>,
    /// The approved pricing setting the figures are checked against; null without cost
    /// access or before one is approved.
    pub settings: Option<PricingValuesDto>,
    pub settings_version_id: Option<Uuid>,
    pub units: Vec<SaleUnitDto>,
    /// The price in force per level and unit.
    pub in_force: Vec<SkuPriceDto>,
    /// Approved prices starting after `as_of`, soonest first.
    pub scheduled: Vec<SkuPriceDto>,
}

impl SkuPricesDto {
    pub fn new(p: SkuPrices, names: &Names) -> Self {
        let average = p.cost.as_ref().and_then(|c| c.average_cost);
        let readable = p.cost.is_some();
        Self {
            sku_id: p.sku.id.as_uuid(),
            stock_code: p.sku.stock_code.to_string(),
            sku_label: p.sku.display_label,
            product_id: p.sku.product_id.as_uuid(),
            product_label: p.sku.product_label,
            as_of: p.day.to_string(),
            branch_id: p.branch.map(|b| b.as_uuid()),
            settings_version_id: p.settings.as_ref().map(|s| s.0.id.as_uuid()),
            settings: p.settings.map(|s| s.1.into()),
            units: p
                .units
                .into_iter()
                .map(|u: SaleUnit| SaleUnitDto {
                    unit_cost: average
                        .filter(|_| readable)
                        .and_then(|a| a.checked_mul(Decimal::from(u.base_quantity)))
                        .map(|c| cost(medina_domain::costing::round_cost(c))),
                    unit_code: u.unit_code,
                    unit_name: u.unit_name,
                    base_quantity: u.base_quantity,
                })
                .collect(),
            cost: p.cost.map(Into::into),
            in_force: p
                .in_force
                .into_iter()
                .map(|l| SkuPriceDto::priced(l, names))
                .collect(),
            scheduled: p
                .scheduled
                .into_iter()
                .map(|l| SkuPriceDto::priced(l, names))
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SkuPricePage {
    /// Latest effective date first; `figures` is null here.
    pub items: Vec<SkuPriceDto>,
    pub next_before: Option<Uuid>,
}

// ---------------------------------------------------------------------------------------
// Price change requests
// ---------------------------------------------------------------------------------------

/// One new price.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PriceLineRequest {
    pub level: PriceLevelDto,
    /// A unit the SKU is sold in (approved, `can_sell`).
    #[schema(example = "box")]
    pub unit_code: String,
    /// KES excluding VAT, at most 2 places; rounded by the approved setting (BD-04).
    #[schema(example = "336.00")]
    pub price: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PriceChangeRequest {
    pub sku_id: Uuid,
    /// `YYYY-MM-DD`: today or later at every branch, at most 366 days ahead.
    #[schema(example = "2027-01-01")]
    pub effective_from: String,
    /// Why, 1-1000 characters (required).
    pub reason: String,
    /// 1-20 prices, one per level and unit.
    pub lines: Vec<PriceLineRequest>,
}

/// Changes to a draft. Absent fields stay; `lines` replaces every line.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PriceChangePatch {
    pub expected_version: i32,
    pub effective_from: Option<String>,
    pub reason: Option<String>,
    pub lines: Option<Vec<PriceLineRequest>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PriceChangeStepRequest {
    /// The `version` you last read.
    pub expected_version: i32,
    /// Required to reject and to override; optional otherwise. 1-1000 characters.
    pub comment: Option<String>,
    /// Approve although a price is under cost × (1 + minimum markup), or the SKU has no
    /// cost to check against. Recorded with the comment.
    #[serde(default)]
    pub override_below_minimum: bool,
}

/// One new price, against the price in force today and the latest cost.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceChangeLineDto {
    pub line_no: i32,
    pub level: PriceLevelDto,
    pub unit_code: String,
    pub base_quantity: i64,
    /// As typed.
    pub requested_price: String,
    /// As rounded by the setting: what takes effect.
    pub price: String,
    /// In force today (main warehouse); null when the level and unit have no price.
    pub current_price: Option<String>,
    pub current_effective_from: Option<String>,
    /// `(price − current) ÷ current`, percent.
    pub change_percent: Option<String>,
    /// The current price against the latest cost ("margin now").
    pub now: Option<PriceFiguresDto>,
    /// The new price against the latest cost ("margin new").
    pub new: PriceFiguresDto,
    /// Recorded at approval: the minimum then, and whether the price was under it.
    pub approved_minimum_price: Option<String>,
    pub approved_below_minimum: Option<bool>,
}

impl From<LineView> for PriceChangeLineDto {
    fn from(v: LineView) -> Self {
        let l: PriceChangeLine = v.line;
        Self {
            line_no: l.line_no,
            level: l.level.into(),
            unit_code: l.unit_code,
            base_quantity: l.base_quantity,
            requested_price: money(l.requested_price),
            price: money(l.price),
            current_price: v.current.as_ref().map(|c| money(c.price)),
            current_effective_from: v.current.as_ref().map(|c| c.effective_from.to_string()),
            change_percent: v.change_percent.map(money),
            now: v.now.map(Into::into),
            new: v.new.into(),
            approved_minimum_price: l.minimum_price.map(money),
            approved_below_minimum: l.below_minimum,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PriceChangeDto {
    pub id: Uuid,
    /// Per organization, from 1 (PCR-00057).
    pub number: i32,
    pub status: ProposalStatusDto,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub product_id: Uuid,
    pub product_label: String,
    pub effective_from: String,
    pub reason: String,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: Uuid,
    pub updated_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<Uuid>,
    pub submitted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    /// Who approved, rejected or withdrew it.
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    /// The approver approved a price under the minimum markup (or without a cost).
    pub below_minimum_overridden: bool,
    /// Average cost per base unit the approval checked against.
    pub average_cost_at_decision: Option<String>,
    /// The pricing setting version the approval checked against.
    pub settings_version_id: Option<Uuid>,
    /// Send back as `expected_version`.
    pub version: i32,
    /// Today at the main warehouse: what `current_price` means.
    pub as_of: String,
    /// The SKU's cost now.
    pub cost: SkuCostDto,
    /// The approved setting now; null before one is approved.
    pub settings: Option<PricingValuesDto>,
    /// Approving now needs `override_below_minimum`; null before settings are approved.
    pub needs_override: Option<bool>,
    pub lines: Vec<PriceChangeLineDto>,
}

impl PriceChangeDto {
    pub fn new(v: PriceChangeView, names: &Names) -> Self {
        let c: PriceChange = v.change;
        Self {
            id: c.id.as_uuid(),
            number: c.number,
            status: c.status.into(),
            sku_id: v.sku.id.as_uuid(),
            stock_code: v.sku.stock_code.to_string(),
            sku_label: v.sku.display_label,
            product_id: v.sku.product_id.as_uuid(),
            product_label: v.sku.product_label,
            effective_from: c.effective_from.to_string(),
            reason: c.reason,
            created_by: c.created_by.as_uuid(),
            created_by_name: names.user(c.created_by),
            created_at: c.created_at,
            updated_by: c.updated_by.as_uuid(),
            updated_by_name: names.user(c.updated_by),
            updated_at: c.updated_at,
            submitted_by: c.submitted_by.map(|u| u.as_uuid()),
            submitted_by_name: names.user_opt(c.submitted_by),
            submitted_at: c.submitted_at,
            decided_by: c.decided_by.map(|u| u.as_uuid()),
            decided_by_name: names.user_opt(c.decided_by),
            decided_at: c.decided_at,
            decision_comment: c.decision_comment,
            below_minimum_overridden: c.below_minimum_overridden,
            average_cost_at_decision: c.average_cost_at_decision.map(cost),
            settings_version_id: c.settings_proposal_id.map(|s| s.as_uuid()),
            version: c.version,
            as_of: v.today.to_string(),
            cost: v
                .cost
                .map(Into::into)
                .unwrap_or_else(|| SkuCostDto::none(v.sku.id.as_uuid())),
            settings: v.settings.map(|s| s.1.into()),
            needs_override: v.needs_override,
            lines: v.lines.into_iter().map(Into::into).collect(),
        }
    }
}

/// A change request in a list.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceChangeSummaryDto {
    pub id: Uuid,
    pub number: i32,
    pub status: ProposalStatusDto,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub product_label: String,
    pub effective_from: String,
    pub reason: String,
    pub line_count: usize,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub below_minimum_overridden: bool,
    pub version: i32,
}

impl PriceChangeSummaryDto {
    pub fn new(
        c: PriceChange,
        sku: &medina_application::ports::pricing::PricedSku,
        names: &Names,
    ) -> Self {
        Self {
            id: c.id.as_uuid(),
            number: c.number,
            status: c.status.into(),
            sku_id: c.sku_id.as_uuid(),
            stock_code: sku.stock_code.to_string(),
            sku_label: sku.display_label.clone(),
            product_label: sku.product_label.clone(),
            effective_from: c.effective_from.to_string(),
            reason: c.reason,
            line_count: c.lines.len(),
            created_by_name: names.user(c.created_by),
            created_at: c.created_at,
            submitted_at: c.submitted_at,
            decided_by_name: names.user_opt(c.decided_by),
            decided_at: c.decided_at,
            below_minimum_overridden: c.below_minimum_overridden,
            version: c.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PriceChangePage {
    /// Newest first.
    pub items: Vec<PriceChangeSummaryDto>,
    pub next_before: Option<Uuid>,
    /// Today at the main warehouse: an approved change dated after it is scheduled, not in
    /// force.
    #[schema(example = "2026-12-06")]
    pub as_of: String,
}
