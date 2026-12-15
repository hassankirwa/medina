//! Products module shapes (phase 1): categories, profiles, reorder rules, the catalogue with
//! stock, its overview, batches with expiry and a SKU's movements. Quantities are whole base
//! units of the SKU (JSON integers, exact); dates are `YYYY-MM-DD`. Phase 2 adds wholesale
//! prices (pricing readers) and cost, margin and value at weighted-average cost (cost readers,
//! BD-43); money is a string.

use medina_application::ports::products::{
    BatchKey, BatchStock, BranchStock, BucketQuantities, CategoryRef, Movement, ProductCategory,
    ProductProfile, ProductRow, ProductStockStatus, ProductsOverview, ReorderRule, SkuSummary,
    StockOverview,
};
use medina_application::products::ProfileInput;
use medina_domain::catalogue::profile::Schedule;
use medina_domain::inventory::{ExpiryPrecision, StockStatus};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BatchId, BranchId, LocationId, ProductCategoryId};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use super::catalogue::{dosage_form_schema, product_kind_schema};
use super::inventory::{PostingKindDto, StockBucketDto};

fn money(d: Decimal) -> String {
    format!("{:.2}", medina_domain::costing::round_money(d))
}

/// The wholesale price of a SKU's default unit (its smallest priced sale unit), with its
/// margin on weighted-average cost for cost readers (BD-43).
#[derive(Debug, Serialize, ToSchema)]
pub struct WholesalePriceDto {
    pub sku_id: Uuid,
    #[schema(example = "box")]
    pub unit_code: String,
    pub base_quantity: i64,
    /// KES excluding VAT, in force today.
    #[schema(example = "320.00")]
    pub price: String,
    pub effective_from: String,
    /// Average cost of one unit, 2 places; null without `pricing.manage`/`pricing.approve`
    /// or before a costed receipt.
    #[schema(example = "248.00")]
    pub unit_cost: Option<String>,
    /// Gross margin `(price − cost) ÷ price`, percent; null as `unit_cost`.
    #[schema(example = "22.50")]
    pub margin_percent: Option<String>,
    /// The margin is under the approved flag threshold, judged on the exact margin; null as
    /// `unit_cost`, or before pricing settings are approved.
    pub margin_flagged: Option<bool>,
}

fn wholesale(s: &SkuSummary) -> Option<WholesalePriceDto> {
    let w = s.wholesale.as_ref()?;
    let costs = medina_domain::pricing::CostBasis::new(
        medina_domain::pricing::Seller::Organization,
        medina_domain::pricing::unit_cost(s.average_cost, w.base_quantity),
        None,
    );
    let check = medina_domain::pricing::check(w.price, costs, None);
    Some(WholesalePriceDto {
        sku_id: s.id.as_uuid(),
        unit_code: w.unit_code.clone(),
        base_quantity: w.base_quantity,
        price: money(w.price),
        effective_from: date(w.effective_from),
        unit_cost: check.unit_cost.map(money),
        margin_percent: check.margin_percent.map(|m| format!("{m:.2}")),
        margin_flagged: s.margin_flagged,
    })
}

fn date(d: Date) -> String {
    d.to_string()
}

fn precision(p: ExpiryPrecision) -> &'static str {
    match p {
        ExpiryPrecision::Day => "day",
        ExpiryPrecision::Month => "month",
    }
}

// ---------------------------------------------------------------------------------------
// Categories and profiles
// ---------------------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct ProductCategoryDto {
    pub id: Uuid,
    #[schema(example = "Analgesics")]
    pub name: String,
    /// Approved products in the category.
    pub product_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl From<ProductCategory> for ProductCategoryDto {
    fn from(c: ProductCategory) -> Self {
        Self {
            id: c.id.as_uuid(),
            name: c.name,
            product_count: c.product_count,
            created_at: c.created_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProductCategoryList {
    /// By name, ignoring case.
    pub items: Vec<ProductCategoryDto>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProductCategoryRequest {
    /// 1-100 characters; spaces are trimmed and runs of spaces kept as one. Unique in the
    /// organization, ignoring case.
    #[schema(example = "Analgesics")]
    pub name: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CategoryRefDto {
    pub id: Uuid,
    pub name: String,
}

impl From<CategoryRef> for CategoryRefDto {
    fn from(c: CategoryRef) -> Self {
        Self {
            id: c.id.as_uuid(),
            name: c.name,
        }
    }
}

/// Over the counter or prescription only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleDto {
    Otc,
    Rx,
}

impl From<Schedule> for ScheduleDto {
    fn from(s: Schedule) -> Self {
        match s {
            Schedule::Otc => Self::Otc,
            Schedule::Rx => Self::Rx,
        }
    }
}

impl From<ScheduleDto> for Schedule {
    fn from(s: ScheduleDto) -> Self {
        match s {
            ScheduleDto::Otc => Self::Otc,
            ScheduleDto::Rx => Self::Rx,
        }
    }
}

/// A product's profile: non-identity facts, editable after approval. A product never given
/// one has every field empty and `version` 0.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProductProfileDto {
    pub product_id: Uuid,
    pub category: Option<CategoryRefDto>,
    pub schedule: Option<ScheduleDto>,
    /// Pharmacy and Poisons Board registration number, as printed.
    pub ppb_registration_number: Option<String>,
    #[schema(example = "Store below 25°C in a dry place")]
    pub storage_instructions: Option<String>,
    /// Kept at 2-8°C.
    pub cold_chain: bool,
    /// May be sold to retail outlets without a pharmacy licence (BD-58).
    pub general_sale: bool,
    /// Send as `expected_version` to change it; 0 before the first write.
    pub version: i32,
    pub updated_by: Option<Uuid>,
    /// The caller made the last change.
    pub updated_by_you: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
}

impl ProductProfileDto {
    pub fn new(p: ProductProfile, caller: Uuid) -> Self {
        Self {
            product_id: p.product_id.as_uuid(),
            category: p.category.map(Into::into),
            schedule: p.schedule.map(Into::into),
            ppb_registration_number: p.ppb_registration_number,
            storage_instructions: p.storage_instructions,
            cold_chain: p.cold_chain,
            general_sale: p.general_sale,
            version: p.version,
            updated_by: p.updated_by.map(|u| u.as_uuid()),
            updated_by_you: p.updated_by.map(|u| u.as_uuid()) == Some(caller),
            updated_at: p.updated_at,
        }
    }
}

/// The whole profile; a field left out is cleared.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProductProfileRequest {
    /// The profile's `version` you last read (0 before the first write).
    pub expected_version: i32,
    /// One of the organization's categories.
    pub category_id: Option<Uuid>,
    pub schedule: Option<ScheduleDto>,
    /// Up to 50 characters; blank clears it.
    pub ppb_registration_number: Option<String>,
    /// Up to 500 characters; blank clears it.
    pub storage_instructions: Option<String>,
    #[serde(default)]
    pub cold_chain: bool,
    /// May be sold to retail outlets without a pharmacy licence (BD-58).
    #[serde(default)]
    pub general_sale: bool,
}

impl From<&ProductProfileRequest> for ProfileInput {
    fn from(r: &ProductProfileRequest) -> Self {
        Self {
            category_id: r.category_id.map(ProductCategoryId::from_uuid),
            schedule: r.schedule.map(|s| Schedule::from(s).as_str().to_owned()),
            ppb_registration_number: r.ppb_registration_number.clone(),
            storage_instructions: r.storage_instructions.clone(),
            cold_chain: r.cold_chain,
            general_sale: r.general_sale,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Reorder rules and stock by branch
// ---------------------------------------------------------------------------------------

/// How stock stands at a branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StockStatusDto {
    /// Some sellable stock, above any reorder level.
    InStock,
    /// Sellable stock at or below the reorder level.
    BelowReorder,
    /// Nothing sellable.
    OutOfStock,
}

impl From<StockStatus> for StockStatusDto {
    fn from(s: StockStatus) -> Self {
        match s {
            StockStatus::InStock => Self::InStock,
            StockStatus::BelowReorder => Self::BelowReorder,
            StockStatus::OutOfStock => Self::OutOfStock,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReorderRuleDto {
    pub branch_id: Uuid,
    pub sku_id: Uuid,
    /// Available stock at or below this is below the reorder level (base units).
    pub reorder_at: i64,
    /// The most to hold (base units); always above `reorder_at`.
    pub max: i64,
    /// Send as `expected_version` to change or remove it.
    pub version: i32,
    pub updated_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl From<ReorderRule> for ReorderRuleDto {
    fn from(r: ReorderRule) -> Self {
        Self {
            branch_id: r.branch_id.as_uuid(),
            sku_id: r.sku_id.as_uuid(),
            reorder_at: r.levels.reorder_at,
            max: r.levels.max,
            version: r.version,
            updated_by: r.updated_by.as_uuid(),
            updated_at: r.updated_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReorderRuleRequest {
    /// The rule's `version` you last read; 0 when the branch has no rule for the SKU yet.
    pub expected_version: i32,
    /// Whole base units, 0 or more.
    pub reorder_at: i64,
    /// Whole base units, above `reorder_at`.
    pub max: i64,
}

/// Stock in base units, by bucket.
#[derive(Debug, Serialize, ToSchema)]
pub struct BucketQuantitiesDto {
    /// Sellable now: `available` stock of batches not expired at the branch's local date.
    pub usable: i64,
    /// The `available` bucket, expired batches included (they are not sellable).
    pub available: i64,
    pub quarantine: i64,
    pub damaged: i64,
    pub expired: i64,
    /// Every bucket.
    pub on_hand: i64,
    /// Of `usable`, held by reservations for orders (ADR 0015).
    pub reserved: i64,
    /// What can still be promised: `usable - reserved` ("Available to sell").
    pub available_to_promise: i64,
}

impl From<BucketQuantities> for BucketQuantitiesDto {
    fn from(q: BucketQuantities) -> Self {
        Self {
            on_hand: q.on_hand(),
            available_to_promise: q.available_to_promise(),
            reserved: q.reserved,
            usable: q.usable,
            available: q.available,
            quarantine: q.quarantine,
            damaged: q.damaged,
            expired: q.expired,
        }
    }
}

/// One SKU at one branch.
#[derive(Debug, Serialize, ToSchema)]
pub struct BranchStockDto {
    pub branch_id: Uuid,
    #[schema(example = "MAIN")]
    pub branch_code: String,
    pub branch_name: String,
    pub quantities: BucketQuantitiesDto,
    pub reorder_rule: Option<ReorderRuleDto>,
    /// `available_to_promise` against the rule.
    pub status: StockStatusDto,
    /// The caller holds `inventory.rules.manage` here.
    pub can_manage_rule: bool,
}

impl BranchStockDto {
    pub fn new(s: BranchStock, can_manage_rule: bool) -> Self {
        Self {
            status: s.status().into(),
            branch_id: s.branch_id.as_uuid(),
            branch_code: s.branch_code,
            branch_name: s.branch_name,
            quantities: s.quantities.into(),
            reorder_rule: s.rule.map(Into::into),
            can_manage_rule,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SkuStockByBranch {
    pub sku_id: Uuid,
    /// Every branch where the caller reads stock (or the one asked for), with or without
    /// stock there.
    pub branches: Vec<BranchStockDto>,
    /// Sums over `branches`.
    pub total: BucketQuantitiesDto,
}

// ---------------------------------------------------------------------------------------
// Catalogue with stock and its overview
// ---------------------------------------------------------------------------------------

/// How a product stands across the branches read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProductStockStatusDto {
    InStock,
    /// A SKU is at or below its reorder level at some branch; stock remains.
    BelowReorder,
    /// The approved SKUs have nothing sellable at the branches read.
    OutOfStock,
    /// No approved SKU yet: nothing can be stocked.
    NoSku,
}

impl From<ProductStockStatus> for ProductStockStatusDto {
    fn from(s: ProductStockStatus) -> Self {
        match s {
            ProductStockStatus::InStock => Self::InStock,
            ProductStockStatus::BelowReorder => Self::BelowReorder,
            ProductStockStatus::OutOfStock => Self::OutOfStock,
            ProductStockStatus::NoSku => Self::NoSku,
        }
    }
}

impl From<ProductStockStatusDto> for ProductStockStatus {
    fn from(s: ProductStockStatusDto) -> Self {
        match s {
            ProductStockStatusDto::InStock => Self::InStock,
            ProductStockStatusDto::BelowReorder => Self::BelowReorder,
            ProductStockStatusDto::OutOfStock => Self::OutOfStock,
            ProductStockStatusDto::NoSku => Self::NoSku,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProductSkuDto {
    pub id: Uuid,
    #[schema(example = "SKU-000123")]
    pub stock_code: String,
    pub display_label: String,
    #[schema(example = "tablet")]
    pub base_unit: String,
    #[schema(example = "box of 100")]
    pub presentation: String,
    /// Sellable over the branches read; null without stock access.
    pub usable: Option<i64>,
    pub on_hand: Option<i64>,
    /// Of `usable`, reserved for orders; null without stock access.
    pub reserved: Option<i64>,
    /// `usable - reserved`; the stock status is judged on it.
    pub available_to_promise: Option<i64>,
    pub stock_status: Option<StockStatusDto>,
    /// Weighted-average cost per base unit, 6 places; null without `pricing.manage` or
    /// `pricing.approve`, or before a costed receipt.
    pub average_cost: Option<String>,
    /// Null without pricing access (`pricing.quote`, `.manage` or `.approve`) or price.
    pub wholesale: Option<WholesalePriceDto>,
}

impl From<SkuSummary> for ProductSkuDto {
    fn from(s: SkuSummary) -> Self {
        Self {
            wholesale: wholesale(&s),
            average_cost: s.average_cost.map(|a| format!("{a:.6}")),
            id: s.id.as_uuid(),
            stock_code: s.stock_code.to_string(),
            display_label: s.display_label,
            base_unit: s.base_unit,
            presentation: s.presentation,
            usable: s.usable,
            on_hand: s.on_hand,
            reserved: s.reserved,
            available_to_promise: s.available_to_promise,
            stock_status: s.status.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProductListItemDto {
    pub id: Uuid,
    #[schema(schema_with = product_kind_schema)]
    pub kind: String,
    /// `draft`, `in_review`, `approved` or `inactive`.
    pub status: String,
    pub display_label: String,
    pub original_label: Option<String>,
    pub atc_code: Option<String>,
    pub manufacturer_name: Option<String>,
    pub brand_name: Option<String>,
    /// Active ingredients, alphabetically.
    pub generic_names: Vec<String>,
    #[schema(schema_with = dosage_form_schema)]
    pub dosage_form: Option<String>,
    pub category: Option<CategoryRefDto>,
    pub schedule: Option<ScheduleDto>,
    pub cold_chain: bool,
    /// Approved SKUs, by stock code.
    pub skus: Vec<ProductSkuDto>,
    /// Sum of the SKUs' sellable stock over the branches read (each SKU in its own base
    /// unit); null without stock access.
    pub usable: Option<i64>,
    pub on_hand: Option<i64>,
    /// Of `usable`, reserved for orders; null without stock access.
    pub reserved: Option<i64>,
    /// `usable - reserved`; the stock status is judged on it.
    pub available_to_promise: Option<i64>,
    pub stock_status: Option<ProductStockStatusDto>,
    /// Earliest expiry of sellable stock, at branches where the caller reads batches.
    pub nearest_expiry: Option<String>,
    /// The first SKU's (by stock code) wholesale price with one; null without pricing access
    /// or price. Prices are the wholesale list, excluding customer agreements.
    pub wholesale: Option<WholesalePriceDto>,
}

impl From<ProductRow> for ProductListItemDto {
    fn from(p: ProductRow) -> Self {
        Self {
            wholesale: p.skus.iter().find_map(wholesale),
            id: p.id.as_uuid(),
            kind: p.kind.as_str().to_owned(),
            status: p.status.as_str().to_owned(),
            display_label: p.display_label,
            original_label: p.original_label,
            atc_code: p.atc_code,
            manufacturer_name: p.manufacturer_name,
            brand_name: p.brand_name,
            generic_names: p.generic_names,
            dosage_form: p.dosage_form,
            category: p.category.map(Into::into),
            schedule: p.schedule.map(Into::into),
            cold_chain: p.cold_chain,
            skus: p.skus.into_iter().map(Into::into).collect(),
            usable: p.usable,
            on_hand: p.on_hand,
            reserved: p.reserved,
            available_to_promise: p.available_to_promise,
            stock_status: p.stock_status.map(Into::into),
            nearest_expiry: p.nearest_expiry.map(date),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProductListPage {
    pub items: Vec<ProductListItemDto>,
    /// Products matching the filters, over every page.
    pub total: i64,
    pub next_cursor: Option<Uuid>,
    /// Stock is shown over these branches; empty without stock access (stock fields null).
    pub stock_branch_ids: Vec<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StockOverviewDto {
    /// Approved products with a SKU at or below its reorder level at a branch, stock left.
    pub below_reorder: i64,
    /// Approved products with SKUs but nothing sellable at the branches read.
    pub out_of_stock: i64,
    /// Approved products without an approved SKU.
    pub without_sku: i64,
    /// Batches with stock that have expired (branch local date). The four batch counts
    /// cover branches with `inventory.batch.read` and are null without it anywhere.
    pub expired_batches: Option<i64>,
    /// Batches with stock expiring in 1-30 days.
    pub expiring_within_30_days: Option<i64>,
    /// Batches with stock expiring in 31-90 days.
    pub expiring_in_31_to_90_days: Option<i64>,
    /// Batches with stock in quarantine.
    pub quarantine_batches: Option<i64>,
    /// Value at weighted-average cost; null without `pricing.manage` or `pricing.approve`.
    pub value: Option<StockValueDto>,
}

/// Stock at weighted-average cost (BD-07) over `stock_branch_ids`, KES excluding VAT.
#[derive(Debug, Serialize, ToSchema)]
pub struct StockValueDto {
    /// On hand in every bucket × average cost; SKUs without a cost are left out.
    #[schema(example = "18400000.00")]
    pub stock_value: String,
    /// SKUs holding stock with no cost yet (received before costing, or never received).
    pub skus_without_cost: i64,
    /// Value of the batches in each expiry card; null without batch read anywhere.
    pub expired_value: Option<String>,
    pub expiring_within_30_days_value: Option<String>,
    pub expiring_in_31_to_90_days_value: Option<String>,
}

/// Figures for the catalogue's summary cards.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProductsOverviewDto {
    pub active_products: i64,
    pub inactive_products: i64,
    /// Approved products whose profile says `rx`.
    pub prescription_products: i64,
    /// Categories holding an approved product.
    pub categories_in_use: i64,
    /// Over `stock_branch_ids`; null without stock access.
    pub stock: Option<StockOverviewDto>,
    pub stock_branch_ids: Vec<Uuid>,
}

impl ProductsOverviewDto {
    pub fn new(o: ProductsOverview, branches: Vec<BranchId>) -> Self {
        Self {
            active_products: o.active_products,
            inactive_products: o.inactive_products,
            prescription_products: o.prescription_products,
            categories_in_use: o.categories_in_use,
            stock: o.stock.map(Into::into),
            stock_branch_ids: branches.iter().map(BranchId::as_uuid).collect(),
        }
    }
}

impl From<StockOverview> for StockOverviewDto {
    fn from(s: StockOverview) -> Self {
        Self {
            below_reorder: s.below_reorder,
            out_of_stock: s.out_of_stock,
            without_sku: s.without_sku,
            expired_batches: s.expired_batches,
            expiring_within_30_days: s.expiring_within_30_days,
            expiring_in_31_to_90_days: s.expiring_in_31_to_90_days,
            quarantine_batches: s.quarantine_batches,
            value: s.value.map(|v| StockValueDto {
                stock_value: money(v.stock_value),
                skus_without_cost: v.skus_without_cost,
                expired_value: v.expired.map(money),
                expiring_within_30_days_value: v.expiring_within_30_days.map(money),
                expiring_in_31_to_90_days_value: v.expiring_in_31_to_90_days.map(money),
            }),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Batches and movements
// ---------------------------------------------------------------------------------------

/// Days to expiry, at the branch's local date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExpiryWindowDto {
    /// Expired: blocked from sale.
    Expired,
    /// 1-30 days left.
    #[serde(rename = "within_30_days")]
    Within30Days,
    /// 31-90 days left.
    #[serde(rename = "within_31_to_90_days")]
    Within31To90Days,
    /// Expired or at most 90 days left.
    ShortDated,
}

/// One batch at one location.
#[derive(Debug, Serialize, ToSchema)]
pub struct BatchStockDto {
    pub batch_id: Uuid,
    #[schema(example = "PN-2406")]
    pub lot_number: String,
    /// The first day the batch may not be used. A month-only expiry is its first day.
    pub expires_on: String,
    /// `day` or `month`.
    pub expiry_precision: String,
    pub manufactured_on: Option<String>,
    /// Days from the branch's local date to `expires_on`; 0 or less means expired.
    pub days_left: i32,
    pub expired: bool,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub base_unit: String,
    pub product_id: Uuid,
    pub product_label: String,
    pub branch_id: Uuid,
    pub branch_code: String,
    pub branch_name: String,
    pub location_id: Uuid,
    pub location_code: String,
    pub location_name: String,
    pub quantities: BucketQuantitiesDto,
    /// First receipt of the batch at this location, if it came in by receipt.
    #[serde(with = "time::serde::rfc3339::option")]
    pub first_received_at: Option<OffsetDateTime>,
    /// The SKU's weighted-average cost per base unit, 6 places; null without
    /// `pricing.manage` or `pricing.approve`, or before a costed receipt.
    pub average_cost: Option<String>,
    /// On hand here (every bucket) × average cost, KES; null as `average_cost`.
    pub value_at_cost: Option<String>,
}

impl From<BatchStock> for BatchStockDto {
    fn from(b: BatchStock) -> Self {
        Self {
            batch_id: b.batch_id.as_uuid(),
            lot_number: b.lot_number,
            expires_on: date(b.expires_on),
            expiry_precision: precision(b.expiry_precision).into(),
            manufactured_on: b.manufactured_on.map(date),
            days_left: b.days_left,
            expired: b.days_left <= 0,
            sku_id: b.sku_id.as_uuid(),
            stock_code: b.stock_code.to_string(),
            sku_label: b.sku_label,
            base_unit: b.base_unit,
            product_id: b.product_id.as_uuid(),
            product_label: b.product_label,
            branch_id: b.branch_id.as_uuid(),
            branch_code: b.branch_code,
            branch_name: b.branch_name,
            location_id: b.location_id.as_uuid(),
            location_code: b.location_code,
            location_name: b.location_name,
            quantities: b.quantities.into(),
            first_received_at: b.first_received_at,
            average_cost: b.average_cost.map(|a| format!("{a:.6}")),
            value_at_cost: b
                .average_cost
                .and_then(|a| a.checked_mul(Decimal::from(b.quantities.on_hand())))
                .map(money),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BatchStockPage {
    /// By expiry (soonest first), then batch and location.
    pub items: Vec<BatchStockDto>,
    pub next_cursor: Option<String>,
}

pub fn batch_cursor(key: BatchKey) -> String {
    format!(
        "{}.{}.{}",
        key.expires_on,
        key.batch.as_uuid(),
        key.location.as_uuid()
    )
}

pub fn parse_batch_cursor(raw: &str) -> Option<BatchKey> {
    let mut parts = raw.split('.');
    let mut ymd = parts.next()?.splitn(3, '-');
    let year: i32 = ymd.next()?.parse().ok()?;
    let month: u8 = ymd.next()?.parse().ok()?;
    let day: u8 = ymd.next()?.parse().ok()?;
    let expires_on =
        Date::from_calendar_date(year, time::Month::try_from(month).ok()?, day).ok()?;
    let batch = Uuid::parse_str(parts.next()?).ok()?;
    let location = Uuid::parse_str(parts.next()?).ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(BatchKey {
        expires_on,
        batch: BatchId::from_uuid(batch),
        location: LocationId::from_uuid(location),
    })
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MovementLineDto {
    pub location_id: Uuid,
    pub location_code: String,
    pub batch_id: Uuid,
    /// Null without `inventory.batch.read` at the branch.
    pub lot_number: Option<String>,
    pub expires_on: Option<String>,
    pub bucket: StockBucketDto,
    /// Signed base units: positive added, negative taken.
    pub quantity: i64,
}

/// A posting that moved the SKU, with its lines for that SKU.
#[derive(Debug, Serialize, ToSchema)]
pub struct MovementDto {
    pub posting_id: Uuid,
    pub branch_id: Uuid,
    pub branch_code: String,
    pub site_seq: i64,
    pub kind: PostingKindDto,
    /// `goods_receipt`, `stock_adjustment`, `quality_decision`, `posting_reversal`…
    pub source_type: String,
    pub source_id: Uuid,
    pub reason: Option<String>,
    pub reverses_posting_id: Option<Uuid>,
    /// Sum of the lines: the net change of the SKU's stock (a bucket move nets to zero).
    pub net_quantity: i64,
    pub posted_by: Uuid,
    pub posted_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub posted_at: OffsetDateTime,
    pub lines: Vec<MovementLineDto>,
}

impl MovementDto {
    pub fn new(m: Movement, batch_detail: bool) -> Self {
        Self {
            net_quantity: m.lines.iter().map(|l| l.quantity).sum(),
            posting_id: m.posting_id.as_uuid(),
            branch_id: m.branch_id.as_uuid(),
            branch_code: m.branch_code,
            site_seq: m.site_seq,
            kind: m.kind.into(),
            source_type: m.source_type,
            source_id: m.source_id,
            reason: m.reason,
            reverses_posting_id: m.reverses.map(|p| p.as_uuid()),
            posted_by: m.posted_by.as_uuid(),
            posted_by_name: m.posted_by_name,
            posted_at: m.posted_at,
            lines: m
                .lines
                .into_iter()
                .map(|l| MovementLineDto {
                    location_id: l.location_id.as_uuid(),
                    location_code: l.location_code,
                    batch_id: l.batch_id.as_uuid(),
                    lot_number: batch_detail.then_some(l.lot_number),
                    expires_on: batch_detail.then(|| date(l.expires_on)),
                    bucket: l.bucket.into(),
                    quantity: l.quantity,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MovementPage {
    /// Newest first.
    pub items: Vec<MovementDto>,
    /// Pass as `before` for older movements; absent on the last page.
    pub next_before: Option<Uuid>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_cursor_round_trips_and_refuses_anything_else() {
        let key = BatchKey {
            expires_on: Date::from_calendar_date(2027, time::Month::March, 1).unwrap(),
            batch: BatchId::new(),
            location: LocationId::new(),
        };
        assert_eq!(parse_batch_cursor(&batch_cursor(key)), Some(key));
        assert_eq!(parse_batch_cursor("2027-03-01.x.y"), None);
        assert_eq!(
            parse_batch_cursor(&format!("{}.extra", batch_cursor(key))),
            None
        );
    }
}
