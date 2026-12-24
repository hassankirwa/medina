//! Port for warehouse plan Phase 3: products' warehouse facts, pack levels, the gaps report and
//! the scan log.

use std::future::Future;

use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use medina_domain::bins::ZoneType;
use medina_domain::inventory::StockBucket;
use medina_domain::scanning::{ScanAction, ScanEntry};
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, OrganizationId, PostingId, ProductId, SkuId,
};

use crate::context::CommandMeta;
use crate::error::AppResult;

/// Another product in the same look-alike group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lookalike {
    pub product_id: ProductId,
    pub name: String,
}

/// What the warehouse knows about a product beyond its profile. A product never edited has
/// version 0 and nothing decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductHandling {
    pub product_id: ProductId,
    /// `None`: the pharmacist has not decided yet.
    pub is_controlled: Option<bool>,
    /// Tenths of a degree Celsius; both or neither.
    pub storage_min_tenths_c: Option<i16>,
    pub storage_max_tenths_c: Option<i16>,
    pub lookalike_group: Option<String>,
    pub slow_mover: bool,
    /// From the product's profile (read here, edited there).
    pub cold_chain: bool,
    pub lookalikes: Vec<Lookalike>,
    pub version: i32,
    pub updated_at: Option<OffsetDateTime>,
}

/// A checked handling edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlingValues {
    pub is_controlled: Option<bool>,
    pub storage_min_tenths_c: Option<i16>,
    pub storage_max_tenths_c: Option<i16>,
    pub lookalike_group: Option<String>,
    pub slow_mover: bool,
}

/// One pack level of a SKU.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackLevel {
    pub unit_code: String,
    /// Packs in one of this unit (1 for the pack itself), from the approved conversions;
    /// `None` when a conversion is missing or not whole.
    pub packs: Option<i64>,
    /// The approved GTIN printed on this unit, if any.
    pub gtin: Option<String>,
}

/// A SKU's pack, case and pallet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkuPackLevels {
    pub sku_id: SkuId,
    pub pack: Option<PackLevel>,
    pub case: Option<PackLevel>,
    pub pallet: Option<PackLevel>,
    /// The SKU's approved units, to choose from.
    pub units: Vec<String>,
    pub version: i32,
}

/// A checked pack-level edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackLevelValues {
    pub pack_unit: String,
    pub case_unit: Option<String>,
    pub pallet_unit: Option<String>,
}

/// What the gaps report says a SKU is missing.
pub const GAP_KINDS: [&str; 5] = [
    "pack_level",
    "pack_gtin",
    "case_size",
    "controlled_flag",
    "temperature_limits",
];

/// One approved SKU with something missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GapRow {
    pub product_id: ProductId,
    pub product_name: String,
    pub sku_id: SkuId,
    pub sku_label: String,
    pub stock_code: i64,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GapReport {
    /// Approved SKUs looked at.
    pub skus: i64,
    /// Those with nothing missing.
    pub complete: i64,
    pub rows: Vec<GapRow>,
}

/// A scan as asked, after the request's own checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanRequest {
    pub branch: BranchId,
    pub raw: String,
    pub entry: ScanEntry,
    pub action: ScanAction,
    pub device: Option<String>,
    /// A move: from and to which locations of `branch`, how many of the scanned unit, and in
    /// which status.
    pub from_location: Option<LocationId>,
    pub to_location: Option<LocationId>,
    pub quantity: Option<i64>,
    pub bucket: StockBucket,
}

/// Why a scan was refused: shown in red with the reason (plan 12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannedSku {
    pub sku_id: SkuId,
    pub product_id: ProductId,
    pub label: String,
    pub stock_code: i64,
    pub unit_code: String,
    pub is_controlled: Option<bool>,
    pub cold_chain: bool,
    pub lookalike_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannedBatch {
    pub batch_id: BatchId,
    pub lot_number: String,
    pub expires_on: Date,
    pub expired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannedLocation {
    pub location_id: LocationId,
    pub branch_id: BranchId,
    pub code: String,
    pub zone_type: ZoneType,
    pub active: bool,
    pub via_alias: Option<String>,
}

/// A recorded scan and what it found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanResult {
    pub id: Uuid,
    pub branch_id: BranchId,
    pub action: ScanAction,
    pub entry: ScanEntry,
    /// `gs1`, `gtin`, `location`, `barcode` or `unknown`.
    pub code_kind: String,
    pub accepted: bool,
    pub refusal: Option<Refusal>,
    pub gtin: Option<String>,
    pub lot: Option<String>,
    pub expiry_printed: Option<String>,
    pub expires_on: Option<Date>,
    pub serial: Option<String>,
    pub sscc: Option<String>,
    pub sku: Option<ScannedSku>,
    pub batch: Option<ScannedBatch>,
    pub location: Option<ScannedLocation>,
    pub posting_id: Option<PostingId>,
    pub event_time: OffsetDateTime,
}

/// The facts a scan's refusal is decided on (see `scanning::refusal`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanFacts {
    pub code_kind: &'static str,
    pub has_gtin: bool,
    pub sku_found: bool,
    pub has_lot: bool,
    pub batch_found: bool,
    pub sscc_only: bool,
    pub expired: bool,
    pub expiry_mismatch: bool,
    pub scanning_enabled: bool,
    /// A location code of another site.
    pub other_site: bool,
}

pub trait ScanStore: Send + Sync {
    /// The product's handling facts; `None` when the product does not exist.
    fn handling(
        &self,
        organization: OrganizationId,
        product: ProductId,
    ) -> impl Future<Output = AppResult<Option<ProductHandling>>> + Send;

    fn write_handling(
        &self,
        meta: &CommandMeta,
        product: ProductId,
        expected_version: i32,
        values: &HandlingValues,
    ) -> impl Future<Output = AppResult<ProductHandling>> + Send;

    fn pack_levels(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> impl Future<Output = AppResult<Option<SkuPackLevels>>> + Send;

    /// Each unit must be one of the SKU's approved units.
    fn write_pack_levels(
        &self,
        meta: &CommandMeta,
        sku: SkuId,
        expected_version: i32,
        values: &PackLevelValues,
    ) -> impl Future<Output = AppResult<SkuPackLevels>> + Send;

    fn gaps(
        &self,
        organization: OrganizationId,
        missing: Option<&str>,
    ) -> impl Future<Output = AppResult<GapReport>> + Send;

    /// Resolves, decides, moves (an accepted move), and records the scan, in one transaction.
    /// The idempotency key makes a retry return the first answer and move nothing more.
    fn scan(
        &self,
        meta: &CommandMeta,
        request: &ScanRequest,
    ) -> impl Future<Output = AppResult<ScanResult>> + Send;

    /// The site's recent scans, newest first.
    fn recent_scans(
        &self,
        organization: OrganizationId,
        branch: BranchId,
        limit: i64,
    ) -> impl Future<Output = AppResult<Vec<ScanResult>>> + Send;
}
