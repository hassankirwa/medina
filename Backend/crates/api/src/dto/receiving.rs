//! Goods receipt shapes (increment 7.3, ADR 0013).

use medina_application::ports::receiving::{GoodsReceipt, ReceiptLine};
use medina_application::receiving::{ReceiptEdit, ReceiptInput, ReceiptLineInput};
use medina_domain::inventory::ExpiryPrecision;
use medina_domain::procurement::receipt::ReceiptStatus;
use medina_domain::shared::ids::{LocationId, PurchaseOrderId};
use serde::{Deserialize, Deserializer, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// `null` clears the field; leaving it out keeps it.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptStatusDto {
    Draft,
    Posted,
}

impl From<ReceiptStatus> for ReceiptStatusDto {
    fn from(s: ReceiptStatus) -> Self {
        match s {
            ReceiptStatus::Draft => Self::Draft,
            ReceiptStatus::Posted => Self::Posted,
        }
    }
}

impl From<ReceiptStatusDto> for ReceiptStatus {
    fn from(s: ReceiptStatusDto) -> Self {
        match s {
            ReceiptStatusDto::Draft => Self::Draft,
            ReceiptStatusDto::Posted => Self::Posted,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReceiptLineRequest {
    /// The purchase order line received against.
    #[schema(example = 1)]
    pub order_line_no: i16,
    /// Ordered goods received, in the order line's unit. Never more than is outstanding.
    #[serde(default)]
    #[schema(example = 6)]
    pub quantity: u64,
    /// The supplier's free goods, in the same unit; not counted against the order.
    #[serde(default)]
    #[schema(example = 1)]
    pub bonus_quantity: u64,
    /// As printed on the pack.
    #[schema(example = "SYN-LOT-001")]
    pub lot_number: String,
    /// `2027-03-31`, or `2027-03` when the pack shows only a month.
    #[schema(example = "2028-06")]
    pub expiry: String,
    #[schema(example = "2025-06-01")]
    pub manufactured_on: Option<String>,
}

impl From<&ReceiptLineRequest> for ReceiptLineInput {
    fn from(l: &ReceiptLineRequest) -> Self {
        Self {
            order_line_no: l.order_line_no,
            quantity: l.quantity,
            bonus_quantity: l.bonus_quantity,
            lot_number: l.lot_number.clone(),
            expiry: l.expiry.clone(),
            manufactured_on: l.manufactured_on.clone(),
        }
    }
}

/// A new draft receipt.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GoodsReceiptRequest {
    /// An issued (or partly received) purchase order.
    pub purchase_order_id: Uuid,
    /// An active, non-transit location of the order's receiving site.
    pub location_id: Uuid,
    /// The supplier's invoice or delivery note number; once per order.
    #[schema(example = "SYN-INV-0042")]
    pub supplier_document: String,
    /// Not after today at the site, `YYYY-MM-DD`.
    #[schema(example = "2026-11-26")]
    pub received_on: String,
    pub notes: Option<String>,
    /// 1-200 lines: one per order line and lot.
    pub lines: Vec<ReceiptLineRequest>,
}

impl From<&GoodsReceiptRequest> for ReceiptInput {
    fn from(r: &GoodsReceiptRequest) -> Self {
        Self {
            purchase_order_id: PurchaseOrderId::from_uuid(r.purchase_order_id),
            location_id: LocationId::from_uuid(r.location_id),
            supplier_document: r.supplier_document.clone(),
            received_on: r.received_on.clone(),
            notes: r.notes.clone(),
            lines: r.lines.iter().map(Into::into).collect(),
        }
    }
}

/// Changes to a draft. Absent fields stay; `null` clears `notes`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GoodsReceiptPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    pub location_id: Option<Uuid>,
    pub supplier_document: Option<String>,
    pub received_on: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<String>, nullable)]
    pub notes: Option<Option<String>>,
    /// Replaces every line.
    pub lines: Option<Vec<ReceiptLineRequest>>,
}

impl From<&GoodsReceiptPatch> for ReceiptEdit {
    fn from(p: &GoodsReceiptPatch) -> Self {
        Self {
            location_id: p.location_id.map(LocationId::from_uuid),
            supplier_document: p.supplier_document.clone(),
            received_on: p.received_on.clone(),
            notes: p.notes.clone(),
            lines: p.lines.as_ref().map(|l| l.iter().map(Into::into).collect()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReceiptLineDto {
    pub line_no: i16,
    pub order_line_no: i16,
    pub sku_id: Uuid,
    /// The order line's unit.
    pub unit_code: String,
    pub quantity: i64,
    pub bonus_quantity: i64,
    pub lot_number: String,
    /// The first day of the month when only a month was printed.
    pub expires_on: String,
    /// `day` or `month`.
    pub expiry_precision: String,
    pub manufactured_on: Option<String>,
    /// The ledger batch, once posted.
    pub batch_id: Option<Uuid>,
}

impl From<ReceiptLine> for ReceiptLineDto {
    fn from(l: ReceiptLine) -> Self {
        Self {
            line_no: l.line_no,
            order_line_no: l.order_line_no,
            sku_id: l.sku_id.as_uuid(),
            unit_code: l.unit_code,
            quantity: l.quantity,
            bonus_quantity: l.bonus_quantity,
            lot_number: l.lot_number,
            expires_on: l.expires_on.to_string(),
            expiry_precision: match l.expiry_precision {
                ExpiryPrecision::Day => "day",
                ExpiryPrecision::Month => "month",
            }
            .into(),
            manufactured_on: l.manufactured_on.map(|d| d.to_string()),
            batch_id: l.batch_id.map(|b| b.as_uuid()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GoodsReceiptDto {
    pub id: Uuid,
    /// Per organization, from 1, without gaps.
    pub number: i64,
    pub purchase_order_id: Uuid,
    /// The order's receiving site.
    pub branch_id: Uuid,
    pub location_id: Uuid,
    pub supplier_document: String,
    pub received_on: String,
    pub notes: Option<String>,
    pub status: ReceiptStatusDto,
    pub lines: Vec<ReceiptLineDto>,
    /// The ledger posting that put the goods into quarantine.
    pub posting_id: Option<Uuid>,
    pub posted_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub posted_at: Option<OffsetDateTime>,
    pub created_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Send back as `expected_version` when editing.
    pub version: i32,
}

impl From<GoodsReceipt> for GoodsReceiptDto {
    fn from(r: GoodsReceipt) -> Self {
        Self {
            id: r.id.as_uuid(),
            number: r.number,
            purchase_order_id: r.purchase_order_id.as_uuid(),
            branch_id: r.branch_id.as_uuid(),
            location_id: r.location_id.as_uuid(),
            supplier_document: r.supplier_document,
            received_on: r.received_on.to_string(),
            notes: r.notes,
            status: r.status.into(),
            lines: r.lines.into_iter().map(Into::into).collect(),
            posting_id: r.posting_id.map(|p| p.as_uuid()),
            posted_by: r.posted_by.map(|u| u.as_uuid()),
            posted_at: r.posted_at,
            created_by: r.created_by.as_uuid(),
            created_at: r.created_at,
            updated_by: r.updated_by.as_uuid(),
            updated_at: r.updated_at,
            version: r.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GoodsReceiptPage {
    /// Newest first.
    pub items: Vec<GoodsReceiptDto>,
    pub next_cursor: Option<Uuid>,
}
