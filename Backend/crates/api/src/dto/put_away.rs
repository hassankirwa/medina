//! Put-away and refill (warehouse plan Phase 5; ADR 0022).

use medina_application::ports::put_away::{
    PickBinSetting, PutAwayDone, RefillSource, UnitRef, WaitingStock, WarehouseTask,
};
use medina_application::put_away::{SuggestedBin, Suggestion};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

fn day(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

#[derive(Debug, Serialize, ToSchema)]
pub struct UnitRefDto {
    pub id: Uuid,
    pub sscc: String,
    /// `pallet` or `case`.
    pub kind: String,
}

impl From<UnitRef> for UnitRefDto {
    fn from(u: UnitRef) -> Self {
        Self {
            id: u.id,
            sscc: u.sscc,
            kind: u.kind,
        }
    }
}

/// Released stock waiting to be put away.
#[derive(Debug, Serialize, ToSchema)]
pub struct WaitingStockDto {
    pub location_id: Uuid,
    pub location_code: String,
    pub zone_type: String,
    pub sku_id: Uuid,
    pub sku_code: String,
    pub product_name: String,
    pub batch_id: Uuid,
    pub lot_number: String,
    #[schema(example = "2027-06-30")]
    pub expires_on: String,
    /// In the SKU's base unit.
    pub quantity: i64,
    pub base_unit: String,
    pub cold_chain: bool,
    /// Null until the pharmacist decides.
    pub controlled: Option<bool>,
    /// Pallets and cases here holding this lot.
    pub units: Vec<UnitRefDto>,
}

impl From<WaitingStock> for WaitingStockDto {
    fn from(w: WaitingStock) -> Self {
        Self {
            location_id: w.location_id.as_uuid(),
            location_code: w.location_code,
            zone_type: w.zone_type.as_str().into(),
            sku_id: w.sku_id.as_uuid(),
            sku_code: w.sku_code,
            product_name: w.product_name,
            batch_id: w.batch_id.as_uuid(),
            lot_number: w.lot_number,
            expires_on: day(w.expires_on),
            quantity: w.quantity,
            base_unit: w.base_unit,
            cold_chain: w.cold_chain,
            controlled: w.controlled,
            units: w.units.into_iter().map(Into::into).collect(),
        }
    }
}

/// Loose stock of one lot (`sku_id`, `batch_id`, `quantity` in base units) or a whole pallet
/// or case (`handling_unit_id`).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PutAwayGoodsRequest {
    pub from_location_id: Uuid,
    pub sku_id: Option<Uuid>,
    pub batch_id: Option<Uuid>,
    pub quantity: Option<i64>,
    pub handling_unit_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SuggestRequest {
    #[serde(flatten)]
    pub goods: PutAwayGoodsRequest,
    /// Straight to a dispatch lane: a whole pallet or case only.
    #[serde(default)]
    pub to_dispatch: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SuggestedBinDto {
    pub location_id: Uuid,
    pub code: String,
    /// "Holds this product already", "Empty" or "Has room".
    pub why: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PutAwaySuggestionDto {
    /// The zone type the goods belong in.
    pub zone_type: String,
    pub bins: Vec<SuggestedBinDto>,
}

impl From<Suggestion> for PutAwaySuggestionDto {
    fn from(s: Suggestion) -> Self {
        Self {
            zone_type: s.zone_type.as_str().into(),
            bins: s
                .bins
                .into_iter()
                .map(|b: SuggestedBin| SuggestedBinDto {
                    location_id: b.id.as_uuid(),
                    code: b.code,
                    why: b.why,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PutAwayRequest {
    #[serde(flatten)]
    pub goods: PutAwayGoodsRequest,
    /// The bin scanned: a suggested one or another that passes the rules.
    pub to_location_id: Uuid,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PutAwayDto {
    pub id: Uuid,
    pub posting_id: Uuid,
    pub from_code: String,
    pub to_code: String,
    pub to_zone_type: String,
    pub handling_unit: Option<UnitRefDto>,
}

impl From<PutAwayDone> for PutAwayDto {
    fn from(d: PutAwayDone) -> Self {
        Self {
            id: d.id,
            posting_id: d.posting_id,
            from_code: d.from_code,
            to_code: d.to_code,
            to_zone_type: d.to_zone_type.as_str().into(),
            handling_unit: d.handling_unit.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PickBinSettingDto {
    pub location_id: Uuid,
    pub location_code: String,
    pub sku_id: Uuid,
    pub sku_code: String,
    pub product_name: String,
    pub base_unit: String,
    pub min_units: i64,
    pub max_units: i64,
    pub on_hand: i64,
    /// The open refill task, if the bin is low.
    pub open_task_id: Option<Uuid>,
    pub version: i32,
}

impl From<PickBinSetting> for PickBinSettingDto {
    fn from(s: PickBinSetting) -> Self {
        Self {
            location_id: s.location_id.as_uuid(),
            location_code: s.location_code,
            sku_id: s.sku_id.as_uuid(),
            sku_code: s.sku_code,
            product_name: s.product_name,
            base_unit: s.base_unit,
            min_units: s.min_units,
            max_units: s.max_units,
            on_hand: s.on_hand,
            open_task_id: s.open_task_id,
            version: s.version,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SetPickBinRequest {
    pub sku_id: Uuid,
    /// In the SKU's base unit; a refill is raised when the bin falls below it.
    pub min_units: i64,
    pub max_units: i64,
    /// Omit for a bin without a setting yet.
    pub expected_version: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RefillSourceDto {
    pub location_id: Uuid,
    pub location_code: String,
    pub batch_id: Uuid,
    pub lot_number: String,
    pub expires_on: String,
    pub quantity: i64,
}

impl From<RefillSource> for RefillSourceDto {
    fn from(s: RefillSource) -> Self {
        Self {
            location_id: s.location_id.as_uuid(),
            location_code: s.location_code,
            batch_id: s.batch_id.as_uuid(),
            lot_number: s.lot_number,
            expires_on: day(s.expires_on),
            quantity: s.quantity,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WarehouseTaskDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    /// `refill`.
    pub kind: String,
    /// `open`, `in_lift`, `done` or `cancelled`.
    pub status: String,
    pub sku_id: Uuid,
    pub sku_code: String,
    pub product_name: String,
    pub base_unit: String,
    pub to_location_id: Uuid,
    pub to_code: String,
    /// What would bring the bin to its maximum when raised.
    pub quantity: i64,
    pub from_location_id: Option<Uuid>,
    pub from_code: Option<String>,
    pub lift_code: Option<String>,
    pub batch_id: Option<Uuid>,
    pub lot_number: Option<String>,
    pub moved_quantity: Option<i64>,
    pub lot_reason: Option<String>,
    /// Null when Medina raised it.
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub done_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub done_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    /// Where to take an open refill from, earliest expiry first (one task read only).
    pub sources: Vec<RefillSourceDto>,
}

impl From<WarehouseTask> for WarehouseTaskDto {
    fn from(t: WarehouseTask) -> Self {
        Self {
            id: t.id,
            branch_id: t.branch_id.as_uuid(),
            kind: t.kind,
            status: t.status,
            sku_id: t.sku_id.as_uuid(),
            sku_code: t.sku_code,
            product_name: t.product_name,
            base_unit: t.base_unit,
            to_location_id: t.to_location_id.as_uuid(),
            to_code: t.to_code,
            quantity: t.quantity,
            from_location_id: t.from_location_id.map(|l| l.as_uuid()),
            from_code: t.from_code,
            lift_code: t.lift_code,
            batch_id: t.batch_id.map(|b| b.as_uuid()),
            lot_number: t.lot_number,
            moved_quantity: t.moved_quantity,
            lot_reason: t.lot_reason,
            created_by_name: t.created_by_name,
            created_at: t.created_at,
            done_by_name: t.done_by_name,
            done_at: t.done_at,
            cancel_reason: t.cancel_reason,
            version: t.version,
            sources: t.sources.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TakeRefillRequest {
    pub expected_version: i32,
    pub from_location_id: Uuid,
    pub batch_id: Uuid,
    /// In the SKU's base unit.
    pub quantity: i64,
    /// Required when an earlier-expiring lot is waiting.
    pub lot_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TaskVersionRequest {
    pub expected_version: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CancelTaskRequest {
    pub expected_version: i32,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TaskListQuery {
    /// `open` (default: open and in the lift) or `all` (the last 200).
    pub status: Option<String>,
}
