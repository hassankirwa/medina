//! Pick list shapes (plan `sales-delivery`, phase 1). Quantities are whole sale units unless
//! named `base`.

use medina_application::ports::fulfilment::{PickBatch, PickLine, PickList, PickListSummary};
use medina_application::ports::names::Names;
use medina_domain::sales::fulfilment::{PickLineStatus, PickListStatus, ShortReason};
use medina_domain::sales::orders::order_code;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::sales_orders::ShortActionDto;

/// `open` while any line is still to pick, then `completed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PickListStatusDto {
    Open,
    Completed,
}

impl From<PickListStatus> for PickListStatusDto {
    fn from(s: PickListStatus) -> Self {
        match s {
            PickListStatus::Open => Self::Open,
            PickListStatus::Completed => Self::Completed,
        }
    }
}

impl From<PickListStatusDto> for PickListStatus {
    fn from(s: PickListStatusDto) -> Self {
        match s {
            PickListStatusDto::Open => Self::Open,
            PickListStatusDto::Completed => Self::Completed,
        }
    }
}

/// `pending` to pick; `picked` in full; `short` with less than asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PickLineStatusDto {
    Pending,
    Picked,
    Short,
}

impl From<PickLineStatus> for PickLineStatusDto {
    fn from(s: PickLineStatus) -> Self {
        match s {
            PickLineStatus::Pending => Self::Pending,
            PickLineStatus::Picked => Self::Picked,
            PickLineStatus::Short => Self::Short,
        }
    }
}

/// Why less was picked than asked (G2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShortReasonDto {
    NotFound,
    Damaged,
    Expired,
    CountShort,
    Other,
}

impl From<ShortReason> for ShortReasonDto {
    fn from(s: ShortReason) -> Self {
        match s {
            ShortReason::NotFound => Self::NotFound,
            ShortReason::Damaged => Self::Damaged,
            ShortReason::Expired => Self::Expired,
            ShortReason::CountShort => Self::CountShort,
            ShortReason::Other => Self::Other,
        }
    }
}

impl From<ShortReasonDto> for ShortReason {
    fn from(s: ShortReasonDto) -> Self {
        match s {
            ShortReasonDto::NotFound => Self::NotFound,
            ShortReasonDto::Damaged => Self::Damaged,
            ShortReasonDto::Expired => Self::Expired,
            ShortReasonDto::CountShort => Self::CountShort,
            ShortReasonDto::Other => Self::Other,
        }
    }
}

/// Base units of one batch at one location: held for the line, or picked.
#[derive(Debug, Serialize, ToSchema)]
pub struct PickBatchDto {
    pub location_id: Uuid,
    pub location_code: String,
    pub batch_id: Uuid,
    pub lot_number: String,
    /// YYYY-MM-DD.
    pub expires_on: String,
    pub base_quantity: i64,
}

impl From<&PickBatch> for PickBatchDto {
    fn from(b: &PickBatch) -> Self {
        Self {
            location_id: b.location_id.as_uuid(),
            location_code: b.location_code.clone(),
            batch_id: b.batch_id.as_uuid(),
            lot_number: b.lot_number.clone(),
            expires_on: b.expires_on.to_string(),
            base_quantity: b.base_quantity,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PickLineDto {
    pub line_no: i32,
    pub order_id: Uuid,
    /// SO-00001.
    pub order_reference: String,
    pub customer_name: Option<String>,
    pub order_line_no: i32,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub unit_code: String,
    /// Base units in one unit.
    pub per_unit: i64,
    /// What happens to a short quantity: backordered or cancelled.
    pub if_short: ShortActionDto,
    /// Units to pick.
    pub quantity: i64,
    pub status: PickLineStatusDto,
    pub picked_quantity: i64,
    pub short_quantity: i64,
    pub short_reason: Option<ShortReasonDto>,
    pub short_note: Option<String>,
    pub swap_reason: Option<String>,
    pub picked_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub picked_at: Option<OffsetDateTime>,
    /// Where to pick from (pending lines): the line's reserved batches, earliest expiry first.
    pub suggested: Vec<PickBatchDto>,
    /// What was taken from the shelf.
    pub picked: Vec<PickBatchDto>,
}

impl PickLineDto {
    fn named(l: &PickLine, names: &Names) -> Self {
        let (stock_code, sku_label) = names.sku(l.sku_id);
        Self {
            line_no: l.line_no,
            order_id: l.order_id.as_uuid(),
            order_reference: order_code(l.order_number),
            customer_name: l.customer_name.clone(),
            order_line_no: l.order_line_no,
            sku_id: l.sku_id.as_uuid(),
            stock_code,
            sku_label,
            unit_code: l.unit_code.clone(),
            per_unit: l.per_unit,
            if_short: l.if_short.into(),
            quantity: l.quantity,
            status: l.status.into(),
            picked_quantity: l.picked_quantity,
            short_quantity: l.short_quantity,
            short_reason: l.short_reason.map(Into::into),
            short_note: l.short_note.clone(),
            swap_reason: l.swap_reason.clone(),
            picked_by_name: names.user_opt(l.picked_by),
            picked_at: l.picked_at,
            suggested: l.suggested.iter().map(Into::into).collect(),
            picked: l.picked.iter().map(Into::into).collect(),
        }
    }
}

/// A pick list (PL-00001) with its lines in walking order.
#[derive(Debug, Serialize, ToSchema)]
pub struct PickListDto {
    pub id: Uuid,
    pub reference: String,
    pub site_id: Uuid,
    pub status: PickListStatusDto,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    pub version: i32,
    pub lines: Vec<PickLineDto>,
}

pub fn pick_list_code(number: i32) -> String {
    format!("PL-{number:05}")
}

impl PickListDto {
    pub fn named(l: &PickList, names: &Names) -> Self {
        Self {
            id: l.id.as_uuid(),
            reference: pick_list_code(l.number),
            site_id: l.site_id.as_uuid(),
            status: l.status.into(),
            created_by_name: names.user(l.created_by),
            created_at: l.created_at,
            completed_at: l.completed_at,
            version: l.version,
            lines: l
                .lines
                .iter()
                .map(|x| PickLineDto::named(x, names))
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PickListSummaryDto {
    pub id: Uuid,
    pub reference: String,
    pub site_id: Uuid,
    pub status: PickListStatusDto,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub order_count: i64,
    pub line_count: i64,
    pub pending_count: i64,
}

impl From<&PickListSummary> for PickListSummaryDto {
    fn from(l: &PickListSummary) -> Self {
        Self {
            id: l.id.as_uuid(),
            reference: pick_list_code(l.number),
            site_id: l.site_id.as_uuid(),
            status: l.status.into(),
            created_at: l.created_at,
            order_count: l.order_count,
            line_count: l.line_count,
            pending_count: l.pending_count,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PickListPage {
    pub items: Vec<PickListSummaryDto>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PickListQuery {
    pub status: Option<PickListStatusDto>,
    pub site_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreatePickListRequest {
    pub site_id: Uuid,
    /// Confirmed orders of the site, 1-50, each once.
    pub order_ids: Vec<Uuid>,
}

/// Units of one batch taken from one location, in the line's unit.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PickTakeDto {
    pub location_id: Uuid,
    pub batch_id: Uuid,
    pub quantity: i64,
}

/// Records one line: the batches taken (a batch the line did not hold is a swap), and why
/// less than asked was picked.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PickLineRequest {
    pub expected_version: i32,
    pub picks: Vec<PickTakeDto>,
    pub short_reason: Option<ShortReasonDto>,
    /// Needed when the reason is `other`.
    pub short_note: Option<String>,
    /// Needed when a swapped batch expires later than the earliest the line held.
    pub swap_reason: Option<String>,
}

/// Nothing (or not all) of a line was found; the rest follows the order line's choice.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ShortLineRequest {
    pub expected_version: i32,
    pub short_reason: ShortReasonDto,
    pub short_note: Option<String>,
}
