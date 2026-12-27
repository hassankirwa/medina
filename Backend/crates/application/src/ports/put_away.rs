//! Storage for put-away and refill (warehouse plan Phase 5; migration
//! `20261226000016_put_away_and_refill`, ADR 0022).

use std::future::Future;

use medina_domain::bins::ZoneType;
use medina_domain::put_away::Storage;
use medina_domain::shared::ids::{BatchId, BranchId, LocationId, OrganizationId, SkuId};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;
use crate::ports::inventory::PostingLine;

/// A pallet or case at the location, with its lots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitRef {
    pub id: Uuid,
    pub sscc: String,
    pub kind: String,
}

/// Released stock waiting to be put away: available stock in a receiving, quarantine, hold
/// or staging zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingStock {
    pub location_id: LocationId,
    pub location_code: String,
    pub zone_type: ZoneType,
    pub sku_id: SkuId,
    pub sku_code: String,
    pub product_name: String,
    pub batch_id: BatchId,
    pub lot_number: String,
    pub expires_on: Date,
    /// In the SKU's base unit.
    pub quantity: i64,
    pub base_unit: String,
    pub cold_chain: bool,
    pub controlled: Option<bool>,
    /// Pallets and cases received here holding this lot.
    pub units: Vec<UnitRef>,
}

/// What the put-away needs to know about a SKU's product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductStorage {
    pub sku_id: SkuId,
    pub product_name: String,
    pub base_unit: String,
    pub storage: Storage,
    pub lookalike_key: Option<String>,
    /// Base units in one case, when the SKU's case level is set.
    pub case_units: Option<i64>,
}

/// An active bin of a zone type at the site, with what it holds now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinCandidate {
    pub id: LocationId,
    pub code: String,
    pub zone_type: ZoneType,
    pub zone_code: String,
    pub aisle: String,
    pub bay: i16,
    pub level: i16,
    pub pick_sequence: Option<i32>,
    pub single_sku: bool,
    pub max_units: Option<i64>,
    /// Every unit in the bin, any SKU and status.
    pub on_hand: i64,
    pub skus: Vec<SkuId>,
    /// Look-alike groups of the products in the bin.
    pub lookalike_keys: Vec<String>,
    /// Why this SKU may not be stored here (database `storage_refusal`).
    pub refusal: Option<String>,
}

/// A location of the site, as the put-away and refill see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationInfo {
    pub id: LocationId,
    pub branch_id: BranchId,
    pub code: String,
    pub zone_type: ZoneType,
    pub hall: Option<i16>,
    pub zone_code: Option<String>,
    pub active: bool,
}

/// One lot of a pallet or case, in its order line's unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitLine {
    pub sku_id: SkuId,
    pub unit_code: String,
    pub batch_id: Option<BatchId>,
    pub lot_number: String,
    pub quantity: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlingUnit {
    pub id: Uuid,
    pub branch_id: BranchId,
    pub sscc: String,
    pub kind: String,
    pub status: String,
    pub location_id: Option<LocationId>,
    pub lines: Vec<UnitLine>,
}

/// A checked put-away: one bin move, and the pallet's new place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PutAwayPlan {
    pub id: Uuid,
    pub site: BranchId,
    pub from: LocationId,
    pub to: LocationId,
    pub handling_unit: Option<Uuid>,
    pub lines: Vec<PostingLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutAwayDone {
    pub id: Uuid,
    pub posting_id: Uuid,
    pub from_code: String,
    pub to_code: String,
    pub to_zone_type: ZoneType,
    pub handling_unit: Option<UnitRef>,
}

/// Minimum and maximum of a pick bin, in base units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickBinSetting {
    pub location_id: LocationId,
    pub location_code: String,
    pub sku_id: SkuId,
    pub sku_code: String,
    pub product_name: String,
    pub base_unit: String,
    pub min_units: i64,
    pub max_units: i64,
    pub on_hand: i64,
    pub open_task_id: Option<Uuid>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetPickBin {
    pub site: BranchId,
    pub location: LocationId,
    pub sku: SkuId,
    pub min_units: i64,
    pub max_units: i64,
    /// None when the bin has no setting yet.
    pub expected_version: Option<i32>,
}

/// Where a refill can come from: released stock of the SKU outside the pick bin, earliest
/// expiry first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefillSource {
    pub location_id: LocationId,
    pub location_code: String,
    pub batch_id: BatchId,
    pub lot_number: String,
    pub expires_on: Date,
    pub quantity: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarehouseTask {
    pub id: Uuid,
    pub branch_id: BranchId,
    pub kind: String,
    pub status: String,
    pub sku_id: SkuId,
    pub sku_code: String,
    pub product_name: String,
    pub base_unit: String,
    pub to_location_id: LocationId,
    pub to_code: String,
    pub quantity: i64,
    pub from_location_id: Option<LocationId>,
    pub from_code: Option<String>,
    pub lift_code: Option<String>,
    pub batch_id: Option<BatchId>,
    pub lot_number: Option<String>,
    pub moved_quantity: Option<i64>,
    pub lot_reason: Option<String>,
    /// None when Medina raised it.
    pub created_by_name: Option<String>,
    pub created_at: OffsetDateTime,
    pub done_by_name: Option<String>,
    pub done_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    /// Filled by the use case on a single read: where to take it from.
    pub sources: Vec<RefillSource>,
}

/// A checked refill take: the first move, from a source into the lift or the pick bin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefillTake {
    pub task: Uuid,
    pub expected_version: i32,
    pub site: BranchId,
    pub from: LocationId,
    pub batch: BatchId,
    pub quantity: i64,
    pub lot_reason: Option<String>,
    /// The goods lift between halls; None when the move goes straight to the pick bin.
    pub lift: Option<LocationId>,
    pub to: LocationId,
    pub sku: SkuId,
    pub unit: String,
}

pub trait PutAwayStore: Send + Sync {
    /// The put-away an earlier request with this idempotency key made, if any.
    fn replayed_put_away(
        &self,
        meta: &CommandMeta,
    ) -> impl Future<Output = AppResult<Option<PutAwayDone>>> + Send;

    /// The task an earlier request with this key and scope returned, if any.
    fn replayed_task(
        &self,
        meta: &CommandMeta,
        scope: &'static str,
    ) -> impl Future<Output = AppResult<Option<WarehouseTask>>> + Send;

    fn waiting_stock(
        &self,
        org: OrganizationId,
        site: BranchId,
    ) -> impl Future<Output = AppResult<Vec<WaitingStock>>> + Send;

    fn product_storage(
        &self,
        org: OrganizationId,
        sku: SkuId,
    ) -> impl Future<Output = AppResult<Option<ProductStorage>>> + Send;

    fn bins_of(
        &self,
        org: OrganizationId,
        site: BranchId,
        zone: ZoneType,
        sku: SkuId,
    ) -> impl Future<Output = AppResult<Vec<BinCandidate>>> + Send;

    fn location_info(
        &self,
        org: OrganizationId,
        id: LocationId,
    ) -> impl Future<Output = AppResult<Option<LocationInfo>>> + Send;

    /// Released units of the SKU and batch at the location.
    fn available(
        &self,
        org: OrganizationId,
        location: LocationId,
        sku: SkuId,
        batch: BatchId,
    ) -> impl Future<Output = AppResult<i64>> + Send;

    fn handling_unit(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<HandlingUnit>>> + Send;

    fn put_away(
        &self,
        meta: &CommandMeta,
        plan: &PutAwayPlan,
    ) -> impl Future<Output = AppResult<PutAwayDone>> + Send;

    fn pick_bin_settings(
        &self,
        org: OrganizationId,
        site: BranchId,
    ) -> impl Future<Output = AppResult<Vec<PickBinSetting>>> + Send;

    fn set_pick_bin(
        &self,
        meta: &CommandMeta,
        input: &SetPickBin,
    ) -> impl Future<Output = AppResult<PickBinSetting>> + Send;

    fn tasks(
        &self,
        org: OrganizationId,
        site: BranchId,
        open_only: bool,
    ) -> impl Future<Output = AppResult<Vec<WarehouseTask>>> + Send;

    fn task(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<WarehouseTask>>> + Send;

    fn refill_sources(
        &self,
        org: OrganizationId,
        site: BranchId,
        sku: SkuId,
        pick_bin: LocationId,
    ) -> impl Future<Output = AppResult<Vec<RefillSource>>> + Send;

    /// The site's goods lift: an active bin of a transfer zone.
    fn lift_of(
        &self,
        org: OrganizationId,
        site: BranchId,
    ) -> impl Future<Output = AppResult<Option<LocationId>>> + Send;

    fn take_refill(
        &self,
        meta: &CommandMeta,
        take: &RefillTake,
    ) -> impl Future<Output = AppResult<WarehouseTask>> + Send;

    fn place_refill(
        &self,
        meta: &CommandMeta,
        task: Uuid,
        expected_version: i32,
    ) -> impl Future<Output = AppResult<WarehouseTask>> + Send;

    fn cancel_task(
        &self,
        meta: &CommandMeta,
        task: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<WarehouseTask>> + Send;
}
