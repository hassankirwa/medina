//! Products module, phase 1: product profiles and categories, reorder rules, and the reads
//! the product screens need (catalogue with stock, overview, batches, movements).
//!
//! Every read takes the branches the caller may read, already checked by
//! `crate::products`; the store never widens them.

use medina_domain::catalogue::classification::ProductKind;
use medina_domain::catalogue::lifecycle::CatalogueStatus;
use medina_domain::catalogue::naming::StockCode;
use medina_domain::catalogue::profile::Schedule;
use medina_domain::inventory::{
    ExpiryPrecision, PostingKind, ReorderLevels, StockBucket, StockStatus,
};
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, OrganizationId, PostingId, ProductCategoryId, ProductId, SkuId,
    UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use medina_domain::shared::amount::Decimal;

use crate::context::CommandMeta;
use crate::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductCategory {
    pub id: ProductCategoryId,
    pub name: String,
    /// Approved products in the category, as of reading.
    pub product_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryRef {
    pub id: ProductCategoryId,
    pub name: String,
}

/// A product's profile. A product never given one has every field empty and version 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductProfile {
    pub product_id: ProductId,
    pub category: Option<CategoryRef>,
    pub schedule: Option<Schedule>,
    pub ppb_registration_number: Option<String>,
    pub storage_instructions: Option<String>,
    pub cold_chain: bool,
    /// May be sold to outlets without a pharmacy licence (BD-58).
    pub general_sale: bool,
    pub version: i32,
    pub updated_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
}

/// A whole profile to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileValues {
    pub category: Option<ProductCategoryId>,
    pub schedule: Option<Schedule>,
    pub ppb_registration_number: Option<String>,
    pub storage_instructions: Option<String>,
    pub cold_chain: bool,
    pub general_sale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReorderRule {
    pub branch_id: BranchId,
    pub sku_id: SkuId,
    pub levels: ReorderLevels,
    pub version: i32,
    pub updated_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// Stock of one SKU, in base units, by bucket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BucketQuantities {
    /// Sellable now: `available` bucket, batch not expired at the branch's local date.
    pub usable: i64,
    pub available: i64,
    pub quarantine: i64,
    pub damaged: i64,
    pub expired: i64,
    /// Of `usable`, held by active reservations for orders (ADR 0015).
    pub reserved: i64,
}

impl BucketQuantities {
    pub fn on_hand(&self) -> i64 {
        self.available + self.quarantine + self.damaged + self.expired
    }

    /// What can still be promised to a customer: `usable` less `reserved`.
    pub fn available_to_promise(&self) -> i64 {
        (self.usable - self.reserved).max(0)
    }
}

/// One SKU at one branch: stock, its rule, and how it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchStock {
    pub branch_id: BranchId,
    pub branch_code: String,
    pub branch_name: String,
    pub quantities: BucketQuantities,
    pub rule: Option<ReorderRule>,
}

impl BranchStock {
    pub fn status(&self) -> StockStatus {
        medina_domain::inventory::stock_status(
            self.quantities.available_to_promise(),
            self.rule.as_ref().map(|r| r.levels),
        )
    }
}

/// How a product stands across the branches read, from its approved SKUs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductStockStatus {
    InStock,
    /// Some SKU is at or below its reorder level at a branch, and stock remains.
    BelowReorder,
    /// The approved SKUs have nothing sellable at the branches read.
    OutOfStock,
    /// No approved SKU: nothing can be stocked yet.
    NoSku,
}

impl ProductStockStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InStock => "in_stock",
            Self::BelowReorder => "below_reorder",
            Self::OutOfStock => "out_of_stock",
            Self::NoSku => "no_sku",
        }
    }
}

/// Which products to list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductFilter {
    pub statuses: Vec<CatalogueStatus>,
    pub text: Option<String>,
    pub category: Option<ProductCategoryId>,
    pub schedule: Option<Schedule>,
    pub stock_status: Option<ProductStockStatus>,
    /// Holding stock of a batch that expires within 90 days (not yet expired).
    pub expiring: bool,
}

/// The branches a read covers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadScope {
    /// Branches with `inventory.stock.read` (and the branch asked for, if any).
    pub stock: Vec<BranchId>,
    /// Of those, branches where lot numbers and expiry dates may also be read.
    pub batches: Vec<BranchId>,
    /// Cost figures may be read: weighted-average cost, margin, stock value at cost
    /// (`pricing.manage` or `pricing.approve`, BD-43).
    pub cost: bool,
    /// Selling prices are read as in force on this day; `None` without price access.
    pub price_day: Option<Date>,
}

/// A price of the organization's list in one unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitPrice {
    pub unit_code: String,
    pub base_quantity: i64,
    pub price: Decimal,
    pub effective_from: Date,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkuSummary {
    pub id: SkuId,
    pub stock_code: StockCode,
    pub display_label: String,
    pub base_unit: String,
    pub presentation: String,
    /// Sellable and on hand over the branches read; `None` without stock scope.
    pub usable: Option<i64>,
    pub on_hand: Option<i64>,
    /// Of `usable`, reserved for orders, and what is left to promise (ADR 0015).
    pub reserved: Option<i64>,
    pub available_to_promise: Option<i64>,
    /// From `available_to_promise` against the reorder rules.
    pub status: Option<StockStatus>,
    /// Weighted-average cost per base unit; `None` without cost scope or before a receipt.
    pub average_cost: Option<Decimal>,
    /// The wholesale price in force in the SKU's smallest priced sale unit (its default
    /// unit); `None` without price scope or price.
    pub wholesale: Option<UnitPrice>,
    /// The wholesale margin is under the approved flag threshold (exact, not rounded);
    /// `None` without cost access, a price, a cost or approved settings.
    pub margin_flagged: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductRow {
    pub id: ProductId,
    pub kind: ProductKind,
    pub status: CatalogueStatus,
    pub display_label: String,
    pub original_label: Option<String>,
    pub atc_code: Option<String>,
    pub manufacturer_name: Option<String>,
    pub brand_name: Option<String>,
    pub generic_names: Vec<String>,
    pub dosage_form: Option<String>,
    pub category: Option<CategoryRef>,
    pub schedule: Option<Schedule>,
    pub cold_chain: bool,
    /// Approved SKUs, by stock code.
    pub skus: Vec<SkuSummary>,
    pub usable: Option<i64>,
    pub on_hand: Option<i64>,
    pub reserved: Option<i64>,
    pub available_to_promise: Option<i64>,
    pub stock_status: Option<ProductStockStatus>,
    /// Earliest expiry of sellable stock at branches whose batches may be read.
    pub nearest_expiry: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductPage {
    pub items: Vec<ProductRow>,
    /// Products matching the filter, on every page.
    pub total: i64,
    pub next_cursor: Option<Uuid>,
}

/// Figures for the catalogue's summary cards.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductsOverview {
    pub active_products: i64,
    pub inactive_products: i64,
    pub prescription_products: i64,
    pub categories_in_use: i64,
    pub stock: Option<StockOverview>,
}

/// Stock figures over the branches read (all `None` in [`ProductsOverview`] without scope).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StockOverview {
    pub below_reorder: i64,
    pub out_of_stock: i64,
    pub without_sku: i64,
    /// Batch counts: `None` without `inventory.batch.read` at any branch read.
    pub expired_batches: Option<i64>,
    pub expiring_within_30_days: Option<i64>,
    pub expiring_in_31_to_90_days: Option<i64>,
    pub quarantine_batches: Option<i64>,
    /// Value at weighted-average cost; `None` without cost scope.
    pub value: Option<StockValue>,
}

/// Stock activity over the branches read, for the inventory overview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventoryActivity {
    /// SKUs with usable stock.
    pub skus_in_stock: i64,
    /// SKUs with stock held for open orders.
    pub skus_reserved: i64,
    /// Batches with stock in the damaged bucket; `None` without batch scope.
    pub damaged_batches: Option<i64>,
    pub transfers: TransferCounts,
    pub adjustments_last_30_days: i64,
    pub postings_last_7_days: i64,
}

/// Open transfers from or to the branches read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransferCounts {
    /// Submitted, waiting for the supplying site's decision.
    pub awaiting_approval: i64,
    /// Approved, not yet dispatched.
    pub awaiting_dispatch: i64,
    /// Dispatched to a branch read.
    pub in_transit_in: i64,
    /// Dispatched from a branch read.
    pub in_transit_out: i64,
}

/// Stock at weighted-average cost over the branches read, exact (round only to show).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StockValue {
    /// Every bucket held, SKUs without a cost left out.
    pub stock_value: Decimal,
    /// SKUs holding stock at the branches read with no cost yet.
    pub skus_without_cost: i64,
    /// Batch values cover branches with batch read; `None` without it anywhere.
    pub expired: Option<Decimal>,
    pub expiring_within_30_days: Option<Decimal>,
    pub expiring_in_31_to_90_days: Option<Decimal>,
}

/// Which window of days to expiry a batch row falls in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpiryWindow {
    /// Expired at the branch's local date.
    Expired,
    /// 1-30 days left.
    Within30Days,
    /// 31-90 days left.
    Within31To90Days,
    /// Expired or at most 90 days left.
    ShortDated,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchFilter {
    pub sku: Option<SkuId>,
    pub product: Option<ProductId>,
    pub expiry: Option<ExpiryWindow>,
    /// Only rows holding stock in this bucket.
    pub bucket: Option<StockBucket>,
}

/// Batch rows are ordered by expiry, batch and location; a page continues after this key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchKey {
    pub expires_on: Date,
    pub batch: BatchId,
    pub location: LocationId,
}

/// The stock of one batch at one location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchStock {
    pub batch_id: BatchId,
    pub lot_number: String,
    pub expires_on: Date,
    pub expiry_precision: ExpiryPrecision,
    pub manufactured_on: Option<Date>,
    /// Days from the branch's local date to expiry; zero or less is expired.
    pub days_left: i32,
    pub sku_id: SkuId,
    pub stock_code: StockCode,
    pub sku_label: String,
    pub base_unit: String,
    pub product_id: ProductId,
    pub product_label: String,
    pub branch_id: BranchId,
    pub branch_code: String,
    pub branch_name: String,
    pub location_id: LocationId,
    pub location_code: String,
    pub location_name: String,
    pub quantities: BucketQuantities,
    /// When the first receipt of this batch at this location was posted.
    pub first_received_at: Option<OffsetDateTime>,
    /// Weighted-average cost per base unit of the SKU; `None` without cost read.
    pub average_cost: Option<Decimal>,
}

impl BatchStock {
    pub fn key(&self) -> BatchKey {
        BatchKey {
            expires_on: self.expires_on,
            batch: self.batch_id,
            location: self.location_id,
        }
    }
}

/// One line of a movement, for the SKU asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovementLine {
    pub location_id: LocationId,
    pub location_code: String,
    pub batch_id: BatchId,
    pub lot_number: String,
    pub expires_on: Date,
    pub bucket: StockBucket,
    pub quantity: i64,
}

/// A posting that moved the SKU, with its lines for that SKU only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Movement {
    pub posting_id: PostingId,
    pub branch_id: BranchId,
    pub branch_code: String,
    pub site_seq: i64,
    pub kind: PostingKind,
    pub source_type: String,
    pub source_id: Uuid,
    pub reason: Option<String>,
    pub reverses: Option<PostingId>,
    pub posted_by: UserId,
    pub posted_by_name: String,
    pub posted_at: OffsetDateTime,
    pub lines: Vec<MovementLine>,
}

pub trait ProductStore: Send + Sync {
    fn list_categories(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<ProductCategory>>> + Send;

    /// A new category; `DUPLICATE_NAME` when the name (case aside) is taken.
    fn create_category(
        &self,
        meta: &CommandMeta,
        name: &str,
    ) -> impl Future<Output = AppResult<ProductCategory>> + Send;

    /// The product's status, or `None` outside the organization.
    fn product_status(
        &self,
        organization: OrganizationId,
        product: ProductId,
    ) -> impl Future<Output = AppResult<Option<CatalogueStatus>>> + Send;

    /// The SKU's status, or `None` outside the organization.
    fn sku_status(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> impl Future<Output = AppResult<Option<CatalogueStatus>>> + Send;

    fn get_profile(
        &self,
        organization: OrganizationId,
        product: ProductId,
    ) -> impl Future<Output = AppResult<ProductProfile>> + Send;

    /// Replaces the profile if it is at `expected_version` (0: none yet) and the product,
    /// read under lock, is a draft or approved.
    fn write_profile(
        &self,
        meta: &CommandMeta,
        product: ProductId,
        expected_version: i32,
        values: &ProfileValues,
    ) -> impl Future<Output = AppResult<ProductProfile>> + Send;

    /// Sets the rule if it is at `expected_version` (0: none yet).
    fn set_rule(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        sku: SkuId,
        expected_version: i32,
        levels: ReorderLevels,
    ) -> impl Future<Output = AppResult<ReorderRule>> + Send;

    /// Removes the rule if it is at `expected_version`.
    fn remove_rule(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        sku: SkuId,
        expected_version: i32,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// The SKU at each of `branches`, in the order given.
    fn sku_branch_stock(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        branches: &[BranchId],
    ) -> impl Future<Output = AppResult<Vec<BranchStock>>> + Send;

    fn list_products(
        &self,
        organization: OrganizationId,
        filter: &ProductFilter,
        scope: &ReadScope,
        after: Option<Uuid>,
        limit: u32,
    ) -> impl Future<Output = AppResult<ProductPage>> + Send;

    fn overview(
        &self,
        organization: OrganizationId,
        scope: &ReadScope,
    ) -> impl Future<Output = AppResult<ProductsOverview>> + Send;

    /// Stock activity over the scope's stock branches (batch figures over its batch branches).
    fn inventory_activity(
        &self,
        organization: OrganizationId,
        scope: &ReadScope,
    ) -> impl Future<Output = AppResult<InventoryActivity>> + Send;

    /// Batch stock at `branches`, ordered by expiry, batch and location, after `after`; at
    /// most `limit` rows.
    fn list_batches(
        &self,
        organization: OrganizationId,
        branches: &[BranchId],
        filter: &BatchFilter,
        after: Option<BatchKey>,
        limit: u32,
        with_cost: bool,
    ) -> impl Future<Output = AppResult<Vec<BatchStock>>> + Send;

    /// Postings at `branches` that moved the SKU, newest first, older than `before`.
    fn sku_movements(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        branches: &[BranchId],
        before: Option<PostingId>,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<Movement>>> + Send;
}
