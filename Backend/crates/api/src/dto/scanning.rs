//! Products and scanning (warehouse plan Phase 3).

use medina_application::ports::scanning::{
    GapReport, GapRow, Lookalike, PackLevel, ProductHandling, Refusal, ScanResult, ScannedBatch,
    ScannedLocation, ScannedSku, SkuPackLevels,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::inventory::StockBucketDto;

#[derive(Debug, Serialize, ToSchema)]
pub struct LookalikeDto {
    pub product_id: Uuid,
    pub name: String,
}

impl From<Lookalike> for LookalikeDto {
    fn from(l: Lookalike) -> Self {
        Self {
            product_id: l.product_id.as_uuid(),
            name: l.name,
        }
    }
}

/// What the warehouse knows about a product beyond its profile. Version 0: never edited.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProductHandlingDto {
    pub product_id: Uuid,
    /// Null until the pharmacist decides.
    pub is_controlled: Option<bool>,
    /// Tenths of a degree Celsius (20 = 2.0 °C), typed from the manufacturer's label.
    #[schema(example = 20)]
    pub storage_min_tenths_c: Option<i16>,
    #[schema(example = 80)]
    pub storage_max_tenths_c: Option<i16>,
    /// Products with the same group name are look-alikes: never placed side by side.
    pub lookalike_group: Option<String>,
    pub slow_mover: bool,
    /// From the product's profile; edit it there.
    pub cold_chain: bool,
    /// Other products in the same look-alike group.
    pub lookalikes: Vec<LookalikeDto>,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    pub updated_at: Option<OffsetDateTime>,
}

impl From<ProductHandling> for ProductHandlingDto {
    fn from(h: ProductHandling) -> Self {
        Self {
            product_id: h.product_id.as_uuid(),
            is_controlled: h.is_controlled,
            storage_min_tenths_c: h.storage_min_tenths_c,
            storage_max_tenths_c: h.storage_max_tenths_c,
            lookalike_group: h.lookalike_group,
            slow_mover: h.slow_mover,
            cold_chain: h.cold_chain,
            lookalikes: h.lookalikes.into_iter().map(Into::into).collect(),
            version: h.version,
            updated_at: h.updated_at,
        }
    }
}

/// The whole handling record, replacing what was there.
#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct ProductHandlingRequest {
    /// The `version` last read (0 before the first write).
    pub expected_version: i32,
    pub is_controlled: Option<bool>,
    pub storage_min_tenths_c: Option<i16>,
    pub storage_max_tenths_c: Option<i16>,
    pub lookalike_group: Option<String>,
    #[serde(default)]
    pub slow_mover: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PackLevelDto {
    pub unit_code: String,
    /// Packs in one of this unit (1 for the pack); null when the conversions do not say.
    pub packs: Option<i64>,
    /// The approved GTIN on this unit, as 14 digits.
    pub gtin: Option<String>,
}

impl From<PackLevel> for PackLevelDto {
    fn from(l: PackLevel) -> Self {
        Self {
            unit_code: l.unit_code,
            packs: l.packs,
            gtin: l.gtin,
        }
    }
}

/// A SKU's pack, case and pallet. Version 0: never set.
#[derive(Debug, Serialize, ToSchema)]
pub struct SkuPackLevelsDto {
    pub sku_id: Uuid,
    pub pack: Option<PackLevelDto>,
    pub case: Option<PackLevelDto>,
    pub pallet: Option<PackLevelDto>,
    /// The SKU's approved units, to choose from.
    pub units: Vec<String>,
    pub version: i32,
}

impl From<SkuPackLevels> for SkuPackLevelsDto {
    fn from(l: SkuPackLevels) -> Self {
        Self {
            sku_id: l.sku_id.as_uuid(),
            pack: l.pack.map(Into::into),
            case: l.case.map(Into::into),
            pallet: l.pallet.map(Into::into),
            units: l.units,
            version: l.version,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct SkuPackLevelsRequest {
    pub expected_version: i32,
    #[schema(example = "pack")]
    pub pack_unit: String,
    #[schema(example = "carton")]
    pub case_unit: Option<String>,
    pub pallet_unit: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GapRowDto {
    pub product_id: Uuid,
    pub product_name: String,
    pub sku_id: Uuid,
    pub sku_label: String,
    pub stock_code: i64,
    /// Any of `pack_level`, `pack_gtin`, `case_size`, `controlled_flag`, `temperature_limits`.
    pub missing: Vec<String>,
}

impl From<GapRow> for GapRowDto {
    fn from(r: GapRow) -> Self {
        Self {
            product_id: r.product_id.as_uuid(),
            product_name: r.product_name,
            sku_id: r.sku_id.as_uuid(),
            sku_label: r.sku_label,
            stock_code: r.stock_code,
            missing: r.missing,
        }
    }
}

/// Approved SKUs missing a GTIN, a case size or the pharmacist's flags.
#[derive(Debug, Serialize, ToSchema)]
pub struct GapReportDto {
    /// Approved SKUs looked at.
    pub skus: i64,
    /// Of those, with nothing missing.
    pub complete: i64,
    pub rows: Vec<GapRowDto>,
}

impl From<GapReport> for GapReportDto {
    fn from(r: GapReport) -> Self {
        Self {
            skus: r.skus,
            complete: r.complete,
            rows: r.rows.into_iter().map(Into::into).collect(),
        }
    }
}

/// `identify` shows what a code is; `move` moves the scanned lot between two locations.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScanActionDto {
    Identify,
    Move,
}

/// `typed` when a person typed the code because it would not scan (plan 8.8).
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScanEntryDto {
    #[default]
    Scanned,
    Typed,
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct ScanRequestDto {
    pub branch_id: Uuid,
    /// What the scanner sent (group separators kept) or what was typed.
    #[schema(example = "(01)09521234001010(17)271130(10)PCM2611T(21)SN0001")]
    pub raw: String,
    pub action: ScanActionDto,
    #[serde(default)]
    pub entry: ScanEntryDto,
    pub device: Option<String>,
    /// A move: the location it leaves.
    pub from_location_id: Option<Uuid>,
    /// A move: the location it goes to.
    pub to_location_id: Option<Uuid>,
    /// A move: how many of the scanned unit.
    pub quantity: Option<i64>,
    /// A move: the stock's status; `available` when left out.
    pub bucket: Option<StockBucketDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ScanRefusalDto {
    #[schema(example = "PACK_EXPIRED")]
    pub code: String,
    pub message: String,
}

impl From<Refusal> for ScanRefusalDto {
    fn from(r: Refusal) -> Self {
        Self {
            code: r.code,
            message: r.message,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ScannedSkuDto {
    pub sku_id: Uuid,
    pub product_id: Uuid,
    pub label: String,
    pub stock_code: i64,
    /// The unit the scanned barcode is printed on.
    pub unit_code: String,
    pub is_controlled: Option<bool>,
    pub cold_chain: bool,
    pub lookalike_group: Option<String>,
}

impl From<ScannedSku> for ScannedSkuDto {
    fn from(s: ScannedSku) -> Self {
        Self {
            sku_id: s.sku_id.as_uuid(),
            product_id: s.product_id.as_uuid(),
            label: s.label,
            stock_code: s.stock_code,
            unit_code: s.unit_code,
            is_controlled: s.is_controlled,
            cold_chain: s.cold_chain,
            lookalike_group: s.lookalike_group,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ScannedBatchDto {
    pub batch_id: Uuid,
    pub lot_number: String,
    #[schema(example = "2027-11-30")]
    pub expires_on: String,
    pub expired: bool,
}

impl From<ScannedBatch> for ScannedBatchDto {
    fn from(b: ScannedBatch) -> Self {
        Self {
            batch_id: b.batch_id.as_uuid(),
            lot_number: b.lot_number,
            expires_on: b.expires_on.to_string(),
            expired: b.expired,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ScannedLocationDto {
    pub location_id: Uuid,
    pub branch_id: Uuid,
    pub code: String,
    pub zone_type: String,
    pub active: bool,
    /// The old code scanned, when it led here through an alias.
    pub via_alias: Option<String>,
}

impl From<ScannedLocation> for ScannedLocationDto {
    fn from(l: ScannedLocation) -> Self {
        Self {
            location_id: l.location_id.as_uuid(),
            branch_id: l.branch_id.as_uuid(),
            code: l.code,
            zone_type: l.zone_type.as_str().into(),
            active: l.active,
            via_alias: l.via_alias,
        }
    }
}

/// A recorded scan: what the code is, and whether it was accepted.
#[derive(Debug, Serialize, ToSchema)]
pub struct ScanResultDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub action: ScanActionDto,
    pub entry: ScanEntryDto,
    /// `gs1`, `gtin`, `location`, `barcode` or `unknown`.
    pub code_kind: String,
    pub accepted: bool,
    pub refusal: Option<ScanRefusalDto>,
    pub gtin: Option<String>,
    pub lot: Option<String>,
    /// As printed, `YYMMDD`.
    pub expiry_printed: Option<String>,
    pub expires_on: Option<String>,
    pub serial: Option<String>,
    pub sscc: Option<String>,
    pub sku: Option<ScannedSkuDto>,
    pub batch: Option<ScannedBatchDto>,
    pub location: Option<ScannedLocationDto>,
    /// The bin move an accepted move made.
    pub posting_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub event_time: OffsetDateTime,
}

impl From<ScanResult> for ScanResultDto {
    fn from(r: ScanResult) -> Self {
        use medina_domain::scanning::{ScanAction, ScanEntry};
        Self {
            id: r.id,
            branch_id: r.branch_id.as_uuid(),
            action: match r.action {
                ScanAction::Identify => ScanActionDto::Identify,
                ScanAction::Move => ScanActionDto::Move,
            },
            entry: match r.entry {
                ScanEntry::Scanned => ScanEntryDto::Scanned,
                ScanEntry::Typed => ScanEntryDto::Typed,
            },
            code_kind: r.code_kind,
            accepted: r.accepted,
            refusal: r.refusal.map(Into::into),
            gtin: r.gtin,
            lot: r.lot,
            expiry_printed: r.expiry_printed,
            expires_on: r.expires_on.map(|d| d.to_string()),
            serial: r.serial,
            sscc: r.sscc,
            sku: r.sku.map(Into::into),
            batch: r.batch.map(Into::into),
            location: r.location.map(Into::into),
            posting_id: r.posting_id.map(|p| p.as_uuid()),
            event_time: r.event_time,
        }
    }
}
