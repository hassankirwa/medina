//! Selling prices and price change requests (BD-04, BD-42, BD-43). Every amount is a
//! string: prices and minimums in KES excluding VAT with 2 places, costs per unit with 6,
//! percentages with 2 (computed exactly, rounded half up only for showing).

use medina_application::ports::names::Names;
use medina_application::ports::pricing::{
    AgreementRef, PriceChange, PriceChangeLine, SaleUnit, SkuPrice,
};
use medina_application::ports::store::Branch;
use medina_application::pricing::{
    LineView, PriceChangeView, PriceListPage, PriceListRow, PricedLevel, SitePrices, SkuPrices,
};
use medina_domain::organization::BranchKind;
use medina_domain::pricing::{PriceCheck, PriceLevel, Seller};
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

/// Whose costs a price is checked on (BD-44).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SellerDto {
    /// The organization list, sold at the main warehouse: markup and margin on the company's
    /// cost; inherited by branches, so it meets the branch minimum.
    Organization,
    /// A branch: markup, margin and minimum on the branch cost (the transfer price).
    Branch,
}

impl From<Seller> for SellerDto {
    fn from(s: Seller) -> Self {
        match s {
            Seller::Organization => Self::Organization,
            Seller::Branch => Self::Branch,
        }
    }
}

/// Which list a price comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriceSourceDto {
    /// The organization price list.
    Organization,
    /// The branch's own approved price.
    Branch,
    /// The customer's price agreement at the site (BD-52).
    Agreement,
}

fn source(branch: Option<medina_domain::shared::ids::BranchId>) -> PriceSourceDto {
    if branch.is_some() {
        PriceSourceDto::Branch
    } else {
        PriceSourceDto::Organization
    }
}

/// Where an approved price comes from: an agreement, a branch's own list or the
/// organization's.
pub(crate) fn price_source(p: &SkuPrice) -> PriceSourceDto {
    if p.agreement_number.is_some() {
        PriceSourceDto::Agreement
    } else {
        source(p.branch_id)
    }
}

/// `AG-0003`.
pub(crate) fn agreement_code(number: i32) -> String {
    format!("AG-{number:04}")
}

/// The customer price agreement a request prices (BD-52).
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceAgreementRefDto {
    pub id: Uuid,
    #[schema(example = "AG-0003")]
    pub number: String,
    pub customer_id: Uuid,
    #[schema(example = "CUS-00118")]
    pub customer_code: String,
    pub customer_name: String,
    /// The selling site (any site, the main warehouse included).
    pub branch_id: Uuid,
    pub valid_from: String,
    pub valid_to: String,
}

impl From<&AgreementRef> for PriceAgreementRefDto {
    fn from(a: &AgreementRef) -> Self {
        Self {
            id: a.id.as_uuid(),
            number: agreement_code(a.number),
            customer_id: a.customer_id.as_uuid(),
            customer_code: a.customer_code.clone(),
            customer_name: a.customer_name.clone(),
            branch_id: a.branch_id.as_uuid(),
            valid_from: a.valid_from.to_string(),
            valid_to: a.valid_to.to_string(),
        }
    }
}

/// A site prices are read at.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceSiteDto {
    pub branch_id: Uuid,
    #[schema(example = "BR-A")]
    pub code: String,
    #[schema(example = "Mombasa branch")]
    pub name: String,
    /// The main warehouse sells from the organization list only.
    pub is_main_warehouse: bool,
}

impl From<&Branch> for PriceSiteDto {
    fn from(b: &Branch) -> Self {
        Self {
            branch_id: b.id.as_uuid(),
            code: b.code.clone(),
            name: b.name.clone(),
            is_main_warehouse: b.kind == BranchKind::MainWarehouse,
        }
    }
}

/// A price against the costs of its unit (BD-04, BD-44). Cost readers only.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceFiguresDto {
    /// The seller's cost of one of the unit, 6 places: average cost per base unit × base
    /// units for the organization list, the branch cost at a branch; null before the SKU's
    /// first costed receipt.
    #[schema(example = "248.000000")]
    pub unit_cost: Option<String>,
    /// The branch cost the minimum is applied to: the branch's own average where it keeps one,
    /// else cost × (1 + transfer markup), 6 places;
    /// null without a cost or approved settings.
    #[schema(example = "252.960000")]
    pub branch_cost: Option<String>,
    /// `(price − cost) ÷ cost`, percent.
    #[schema(example = "29.03")]
    pub markup_percent: Option<String>,
    /// Gross margin `(price − cost) ÷ price`, percent.
    #[schema(example = "22.50")]
    pub margin_percent: Option<String>,
    /// Branch cost × (1 + the branch-selling markup) up to the cent; null without a cost or
    /// approved settings.
    #[schema(example = "278.26")]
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
            branch_cost: c.branch_cost.map(cost),
            markup_percent: c.markup_percent.map(money),
            margin_percent: c.margin_percent.map(money),
            minimum_price: c.minimum_price.map(money),
            below_minimum: c.below_minimum,
            margin_flagged: c.margin_flagged,
        }
    }
}

/// An approved price: of the organization's list, a branch's own list or an agreement.
#[derive(Debug, Serialize, ToSchema)]
pub struct SkuPriceDto {
    pub id: Uuid,
    pub source: PriceSourceDto,
    /// The agreement whose price it is (`AG-0003`); null on a list.
    pub agreement_number: Option<String>,
    /// The branch whose own price it is; null on the organization list and an agreement.
    pub branch_id: Option<Uuid>,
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
            source: price_source(&p),
            agreement_number: p.agreement_number.map(agreement_code),
            branch_id: p.branch_id.map(|b| b.as_uuid()),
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
    pub branch: Option<PriceSiteDto>,
    /// Whose costs `figures` are on: a branch's, or the company's.
    pub seller: SellerDto,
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
            branch_id: p.branch.as_ref().map(|b| b.id.as_uuid()),
            branch: p.branch.as_ref().map(Into::into),
            seller: p.seller.into(),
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
    /// Set this branch's own prices (a branch, never the main warehouse); leave out for the
    /// organization list, which every branch without its own price follows (BD-44).
    #[serde(default)]
    pub branch_id: Option<Uuid>,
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
    /// The SKU the line prices (every line of a one-product request names the same one).
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub product_id: Uuid,
    pub product_label: String,
    pub level: PriceLevelDto,
    pub unit_code: String,
    pub base_quantity: i64,
    /// As typed.
    pub requested_price: String,
    /// As rounded by the setting: what takes effect.
    pub price: String,
    /// In force today where the change applies (the branch, or the main warehouse); null when
    /// the level and unit have no price.
    pub current_price: Option<String>,
    pub current_effective_from: Option<String>,
    /// At a branch, whether the current price is its own or the organization's it inherits.
    pub current_source: Option<PriceSourceDto>,
    pub current_price_change_number: Option<i32>,
    /// `(price − current) ÷ current`, percent.
    pub change_percent: Option<String>,
    /// The current price against the latest cost ("margin now").
    pub now: Option<PriceFiguresDto>,
    /// The new price against the latest cost ("margin new").
    pub new: PriceFiguresDto,
    /// Recorded at approval: the minimum then, and whether the price was under it.
    pub approved_minimum_price: Option<String>,
    pub approved_below_minimum: Option<bool>,
    /// The SKU's average cost per base unit the approval checked against.
    pub approved_average_cost: Option<String>,
}

impl From<LineView> for PriceChangeLineDto {
    fn from(v: LineView) -> Self {
        let l: PriceChangeLine = v.line;
        Self {
            line_no: l.line_no,
            sku_id: v.sku.id.as_uuid(),
            stock_code: v.sku.stock_code.to_string(),
            sku_label: v.sku.display_label,
            product_id: v.sku.product_id.as_uuid(),
            product_label: v.sku.product_label,
            level: l.level.into(),
            unit_code: l.unit_code,
            base_quantity: l.base_quantity,
            requested_price: money(l.requested_price),
            price: money(l.price),
            current_price: v.current.as_ref().map(|c| money(c.price)),
            current_effective_from: v.current.as_ref().map(|c| c.effective_from.to_string()),
            current_source: v.current.as_ref().map(price_source),
            current_price_change_number: v.current.as_ref().map(|c| c.price_change_number),
            change_percent: v.change_percent.map(money),
            now: v.now.map(Into::into),
            new: v.new.into(),
            approved_minimum_price: l.minimum_price.map(money),
            approved_below_minimum: l.below_minimum,
            approved_average_cost: l.average_cost.map(cost),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PriceChangeDto {
    pub id: Uuid,
    /// Per organization, from 1 (PCR-00057).
    pub number: i32,
    pub status: ProposalStatusDto,
    /// The branch whose own prices it sets, or the site of the agreement it prices; null for
    /// the organization list.
    pub branch: Option<PriceSiteDto>,
    /// The customer agreement it prices; null for the organization's or a branch's list.
    pub agreement: Option<PriceAgreementRefDto>,
    /// Whose costs the figures are on.
    pub seller: SellerDto,
    /// The one SKU of a request made from its product's page; null for an imported request
    /// that prices many products (each line names its SKU).
    pub sku_id: Option<Uuid>,
    pub stock_code: Option<String>,
    pub sku_label: Option<String>,
    pub product_id: Option<Uuid>,
    pub product_label: Option<String>,
    /// How many products the lines price.
    pub product_count: usize,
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
    /// Today at the branch, or at the main warehouse: what `current_price` means.
    pub as_of: String,
    /// The SKU's cost now; null for a multi-product request (see each line's figures).
    pub cost: Option<SkuCostDto>,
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
            seller: v.seller.into(),
            agreement: c.agreement.as_ref().map(Into::into),
            branch: v.branch.as_ref().map(Into::into),
            sku_id: v.sku.as_ref().map(|s| s.id.as_uuid()),
            stock_code: v.sku.as_ref().map(|s| s.stock_code.to_string()),
            sku_label: v.sku.as_ref().map(|s| s.display_label.clone()),
            product_id: v.sku.as_ref().map(|s| s.product_id.as_uuid()),
            product_label: v.sku.as_ref().map(|s| s.product_label.clone()),
            product_count: v.product_count,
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
            cost: v.sku.as_ref().map(|s| {
                v.cost
                    .map(Into::into)
                    .unwrap_or_else(|| SkuCostDto::none(s.id.as_uuid()))
            }),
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
    /// The branch whose own prices it sets, or the agreement's site; null for the
    /// organization list.
    pub branch: Option<PriceSiteDto>,
    /// The customer agreement it prices; null for the organization's or a branch's list.
    pub agreement: Option<PriceAgreementRefDto>,
    /// The one SKU of a one-product request; null for an imported, multi-product one.
    pub sku_id: Option<Uuid>,
    pub stock_code: Option<String>,
    pub sku_label: Option<String>,
    pub product_label: Option<String>,
    pub effective_from: String,
    pub reason: String,
    pub line_count: usize,
    /// How many SKUs the lines price.
    pub sku_count: usize,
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
        sku: Option<&medina_application::ports::pricing::PricedSku>,
        branch: Option<&Branch>,
        names: &Names,
    ) -> Self {
        let sku_count = c
            .lines
            .iter()
            .map(|l| l.sku_id)
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        Self {
            id: c.id.as_uuid(),
            number: c.number,
            status: c.status.into(),
            branch: branch.map(Into::into),
            agreement: c.agreement.as_ref().map(Into::into),
            sku_id: c.sku_id.map(|s| s.as_uuid()),
            stock_code: sku.map(|s| s.stock_code.to_string()),
            sku_label: sku.map(|s| s.display_label.clone()),
            product_label: sku.map(|s| s.product_label.clone()),
            effective_from: c.effective_from.to_string(),
            reason: c.reason,
            line_count: c.lines.len(),
            sku_count,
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

// ---------------------------------------------------------------------------------------
// Prices by branch (BD-44)
// ---------------------------------------------------------------------------------------

/// What one site sells a SKU at today.
#[derive(Debug, Serialize, ToSchema)]
pub struct SitePricesDto {
    pub branch: PriceSiteDto,
    /// Today at the site.
    pub as_of: String,
    /// Whose costs `figures` are on.
    pub seller: SellerDto,
    /// Per level and unit: the branch's own price where it has one, else the organization's.
    pub prices: Vec<SkuPriceDto>,
}

impl SitePricesDto {
    pub fn new(s: SitePrices, names: &Names) -> Self {
        Self {
            branch: (&s.branch).into(),
            as_of: s.day.to_string(),
            seller: s.seller.into(),
            prices: s
                .prices
                .into_iter()
                .map(|p| SkuPriceDto::new(p.price, p.check, names))
                .collect(),
        }
    }
}

/// A SKU's selling prices at every site, main warehouse first.
#[derive(Debug, Serialize, ToSchema)]
pub struct BranchPricesDto {
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub product_label: String,
    /// Weighted-average cost (BD-07); null without `pricing.manage` or `pricing.approve`.
    pub cost: Option<SkuCostDto>,
    pub sites: Vec<SitePricesDto>,
}

/// One row of the price lists screen: what one site sells one SKU's unit at.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceListRowDto {
    pub sku_id: Uuid,
    pub product_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub product_label: String,
    pub branch: PriceSiteDto,
    pub unit_code: String,
    pub base_quantity: i64,
    /// What the site sells at: its own price, else the organization's.
    pub price: String,
    pub source: PriceSourceDto,
    pub effective_from: String,
    pub price_change_number: i32,
    /// The organization list's price for the level and unit, when it has one.
    pub organization_price: Option<String>,
    /// Null without `pricing.manage` or `pricing.approve`.
    pub figures: Option<PriceFiguresDto>,
}

impl From<PriceListRow> for PriceListRowDto {
    fn from(r: PriceListRow) -> Self {
        Self {
            sku_id: r.listed.sku_id.as_uuid(),
            product_id: r.listed.product_id.as_uuid(),
            stock_code: r.listed.stock_code.to_string(),
            sku_label: r.listed.sku_label,
            product_label: r.listed.product_label,
            branch: (&r.branch).into(),
            unit_code: r.listed.unit_code,
            base_quantity: r.listed.base_quantity,
            price: money(r.listed.price),
            source: source(r.listed.branch_id),
            effective_from: r.listed.effective_from.to_string(),
            price_change_number: r.listed.price_change_number,
            organization_price: r.organization_price.map(money),
            figures: r.check.map(Into::into),
        }
    }
}

/// Rows in scope before the filters `branch_only`, `below_minimum` and `margin_flagged`.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceListCountsDto {
    pub branch_prices: usize,
    /// Null without cost access.
    pub below_minimum: Option<usize>,
    pub margin_flagged: Option<usize>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PriceListPageDto {
    pub level: PriceLevelDto,
    /// Today at the main warehouse: the prices in force on it.
    pub as_of: String,
    /// Every site you read prices at, main warehouse first: the branch choices.
    pub sites: Vec<PriceSiteDto>,
    /// The approved pricing setting the figures use; null without cost access or before one
    /// is approved.
    pub settings: Option<PricingValuesDto>,
    pub items: Vec<PriceListRowDto>,
    /// Rows after the filters, over every page.
    pub total: usize,
    /// Pass as `offset` for the next page; null on the last.
    pub next_offset: Option<u32>,
    pub counts: PriceListCountsDto,
}

impl From<PriceListPage> for PriceListPageDto {
    fn from(p: PriceListPage) -> Self {
        Self {
            level: p.level.into(),
            as_of: p.day.to_string(),
            sites: p.sites.iter().map(Into::into).collect(),
            settings: p.settings.map(|s| s.1.into()),
            items: p.rows.into_iter().map(Into::into).collect(),
            total: p.total,
            next_offset: p.next_offset,
            counts: PriceListCountsDto {
                branch_prices: p.counts.branch_prices,
                below_minimum: p.counts.below_minimum,
                margin_flagged: p.counts.margin_flagged,
            },
        }
    }
}

// ----------------------------------------------------------------- import

/// Which list an import file is for.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceImportListDto {
    /// `ORG` or the branch's code.
    pub code: String,
    /// The branch; null for the organization list.
    pub branch: Option<PriceSiteDto>,
}

/// A column of the file and the field it was matched to.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceImportColumnDto {
    pub file_column: String,
    /// `product_code`, `branch_code`, `price_level`, `new_price` or `effective_date`; null
    /// when the column is ignored (information, costs).
    pub field: Option<String>,
    /// The first data row's value.
    pub sample: String,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriceImportRowResultDto {
    /// Becomes a line of the request.
    Ok,
    /// Blank or already the price: left out.
    NoChange,
    /// Fix the file: left out.
    Error,
}

/// One data row of the file as checked.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceImportRowDto {
    /// The row's number in the file (the header is row 1).
    pub row: usize,
    pub product_code: String,
    pub price_level: String,
    pub sku_id: Option<Uuid>,
    pub product_label: Option<String>,
    pub level: Option<PriceLevelDto>,
    pub unit_code: Option<String>,
    /// As typed.
    pub new_price_text: String,
    /// Rounded by the pricing setting: what the request would set.
    pub new_price: Option<String>,
    pub current_price: Option<String>,
    pub current_source: Option<PriceSourceDto>,
    /// The new price against the cost; null without `pricing.manage`/`pricing.approve`.
    pub figures: Option<PriceFiguresDto>,
    pub result: PriceImportRowResultDto,
    /// Why it is an error, or what to know about it.
    pub notes: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PriceImportCountsDto {
    pub ok: usize,
    pub no_change: usize,
    pub errors: usize,
    /// Ok rows whose approval needs the below-minimum override; null without cost access.
    pub below_minimum: Option<usize>,
    pub margin_flagged: Option<usize>,
}

/// An import file as read and checked; nothing is stored.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceImportCheckDto {
    pub file_name: String,
    /// `xlsx` (any workbook) or `csv`.
    pub format: String,
    pub sheet: Option<String>,
    pub columns: Vec<PriceImportColumnDto>,
    /// Null when no row names a list this organization has.
    pub list: Option<PriceImportListDto>,
    pub effective_from: String,
    pub settings: Option<PricingValuesDto>,
    pub rows: Vec<PriceImportRowDto>,
    pub counts: PriceImportCountsDto,
}

impl From<medina_application::price_import::ImportCheck> for PriceImportCheckDto {
    fn from(c: medina_application::price_import::ImportCheck) -> Self {
        use medina_application::price_import::{ImportList, RowResult};
        Self {
            file_name: c.file_name,
            format: c.format.extension().to_string(),
            sheet: c.sheet,
            columns: c
                .columns
                .into_iter()
                .map(|m| PriceImportColumnDto {
                    file_column: m.file_column,
                    field: m.field.map(String::from),
                    sample: m.sample,
                })
                .collect(),
            list: c.list.map(|l| match l {
                ImportList::Organization => PriceImportListDto {
                    code: medina_application::price_import::ORGANIZATION_CODE.into(),
                    branch: None,
                },
                ImportList::Branch(b) => PriceImportListDto {
                    code: b.code.clone(),
                    branch: Some((&b).into()),
                },
            }),
            effective_from: c.effective_from.to_string(),
            settings: c.settings.map(Into::into),
            rows: c
                .rows
                .into_iter()
                .map(|r| PriceImportRowDto {
                    row: r.row,
                    product_code: r.product_code,
                    price_level: r.price_level,
                    sku_id: r.sku.as_ref().map(|s| s.id.as_uuid()),
                    product_label: r.sku.map(|s| s.product_label),
                    level: r.level.map(Into::into),
                    unit_code: r.unit_code,
                    new_price_text: r.new_price_text,
                    new_price: r.new_price.map(money),
                    current_price: r.current.as_ref().map(|p| money(p.price)),
                    current_source: r.current.as_ref().map(price_source),
                    figures: r.check.map(Into::into),
                    result: match r.result {
                        RowResult::Ok => PriceImportRowResultDto::Ok,
                        RowResult::NoChange => PriceImportRowResultDto::NoChange,
                        RowResult::Error => PriceImportRowResultDto::Error,
                    },
                    notes: r.notes,
                })
                .collect(),
            counts: PriceImportCountsDto {
                ok: c.counts.ok,
                no_change: c.counts.no_change,
                errors: c.counts.errors,
                below_minimum: c.counts.below_minimum,
                margin_flagged: c.counts.margin_flagged,
            },
        }
    }
}

/// One price of an imported request.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ImportedLineRequest {
    pub sku_id: Uuid,
    pub level: PriceLevelDto,
    #[schema(example = "box")]
    pub unit_code: String,
    /// KES excluding VAT, at most 2 places; rounded by the approved setting.
    #[schema(example = "299.00")]
    pub price: String,
}

/// A multi-product price change on one list: the Ok rows of a checked import.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ImportedPriceChangeRequest {
    /// A branch's own list; leave out for the organization list.
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[schema(example = "2027-01-01")]
    pub effective_from: String,
    /// Why, 1-1000 characters.
    pub reason: String,
    /// 1-5,000 prices, one per SKU, level and unit.
    pub lines: Vec<ImportedLineRequest>,
}
