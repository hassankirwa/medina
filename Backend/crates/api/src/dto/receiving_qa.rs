//! Receiving, quarantine and QA (warehouse plan Phase 4): scans against a draft receipt,
//! pallets, the controlled count, QA reviews, the QA queue and receiving exceptions.

use medina_application::ports::names::Names;
use medina_application::ports::receiving_qa::{
    HandlingUnit, QualityReview, QueueLine, ReceiptWitness, ReceiveScanResult, ReceivingException,
    ReceivingState,
};
use medina_application::receiving_qa::{ExceptionInput, ReceiveScanInput, ReviewInput};
use medina_domain::scanning::ScanEntry;
use medina_domain::shared::ids::{HandlingUnitId, LocationId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::inventory::StockBucketDto;
use super::receiving::{GoodsReceiptDto, QualityOutcomeDto};

/// One scan at receiving.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReceiveScanRequest {
    /// As the scanner sent it (group separators kept), or as typed.
    #[schema(example = "0109521234000019102411A1721063037\u{1d}10LOT-77")]
    pub raw: String,
    /// `scanned` (the default) or `typed`.
    pub entry: Option<String>,
    pub device: Option<String>,
    /// The open pallet the case goes onto.
    pub handling_unit_id: Option<Uuid>,
    /// How many of the scanned unit; AI 37 or 30 on the code, or 1, when absent.
    pub count: Option<i64>,
    /// For a bare SSCC: `pallet` (the default) or `case`.
    pub unit_kind: Option<String>,
}

impl From<&ReceiveScanRequest> for ReceiveScanInput {
    fn from(r: &ReceiveScanRequest) -> Self {
        Self {
            raw: r.raw.clone(),
            entry: match r.entry.as_deref() {
                Some("typed") => ScanEntry::Typed,
                _ => ScanEntry::Scanned,
            },
            device: r.device.clone(),
            handling_unit: r.handling_unit_id.map(HandlingUnitId::from_uuid),
            count: r.count,
            unit_kind: r.unit_kind.clone(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReceiveScanDto {
    pub scan_id: Uuid,
    /// `accepted` or `refused`.
    pub result: String,
    /// `NOT_A_PRODUCT_CODE`, `UNKNOWN_PRODUCT`, `NOT_ON_ORDER`, `OVER_DELIVERY`, `EXPIRED`,
    /// `LOT_AND_EXPIRY_NEEDED`, `UNIT_NOT_WHOLE`, `LOT_EXPIRY_MISMATCH` or `SSCC_KNOWN`.
    pub refusal_code: Option<String>,
    pub refusal_message: Option<String>,
    /// `pallet` or `item`.
    pub kind: String,
    pub handling_unit_id: Option<Uuid>,
    pub sscc: Option<String>,
    pub sku_id: Option<Uuid>,
    pub stock_code: Option<String>,
    pub sku_label: Option<String>,
    pub gtin: Option<String>,
    pub lot_number: Option<String>,
    pub expires_on: Option<String>,
    /// Added to the receipt, in the order line's unit.
    pub quantity: Option<i64>,
    pub order_line_no: Option<i16>,
    /// The exception raised for buying (unknown, not on the order, too many).
    pub exception_id: Option<Uuid>,
    pub receipt: Option<GoodsReceiptDto>,
}

impl ReceiveScanDto {
    pub fn named(r: ReceiveScanResult, names: &Names) -> Self {
        let sku = r.sku_id.map(|s| names.sku(s));
        Self {
            scan_id: r.scan_id,
            result: r.result,
            refusal_code: r.refusal_code,
            refusal_message: r.refusal_message,
            kind: r.kind,
            handling_unit_id: r.handling_unit_id.map(|h| h.as_uuid()),
            sscc: r.sscc,
            sku_id: r.sku_id.map(|s| s.as_uuid()),
            stock_code: sku.as_ref().map(|s| s.0.clone()),
            sku_label: sku.map(|s| s.1),
            gtin: r.gtin,
            lot_number: r.lot_number,
            expires_on: r.expires_on.map(|d| d.to_string()),
            quantity: r.quantity,
            order_line_no: r.order_line_no,
            exception_id: r.exception_id.map(|x| x.as_uuid()),
            receipt: r.receipt.map(|g| GoodsReceiptDto::named(g, names)),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HandlingUnitContentDto {
    pub line_no: i16,
    pub order_line_no: i16,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub unit_code: String,
    pub lot_number: String,
    pub expires_on: String,
    pub quantity: i64,
    pub serials: Vec<String>,
}

/// A pallet or case by its SSCC. A mixed-lot pallet has one content line per lot.
#[derive(Debug, Serialize, ToSchema)]
pub struct HandlingUnitDto {
    pub id: Uuid,
    pub sscc: String,
    /// `pallet` or `case`.
    pub kind: String,
    /// `supplier` or `medina`.
    pub issuer: String,
    /// `receiving`, `received` or `emptied`.
    pub status: String,
    pub location_id: Option<Uuid>,
    pub location_code: Option<String>,
    pub contents: Vec<HandlingUnitContentDto>,
    pub version: i32,
}

impl HandlingUnitDto {
    pub fn named(h: HandlingUnit, names: &Names) -> Self {
        Self {
            id: h.id.as_uuid(),
            sscc: h.sscc,
            kind: h.kind.as_str().into(),
            issuer: h.issuer,
            status: h.status,
            location_id: h.location_id.map(|l| l.as_uuid()),
            location_code: h.location_id.map(|l| names.location(l).code),
            contents: h
                .contents
                .into_iter()
                .map(|c| {
                    let (stock_code, sku_label) = names.sku(c.sku_id);
                    HandlingUnitContentDto {
                        line_no: c.line_no,
                        order_line_no: c.order_line_no,
                        sku_id: c.sku_id.as_uuid(),
                        stock_code,
                        sku_label,
                        unit_code: c.unit_code,
                        lot_number: c.lot_number,
                        expires_on: c.expires_on.to_string(),
                        quantity: c.quantity,
                        serials: c.serials,
                    }
                })
                .collect(),
            version: h.version,
        }
    }
}

/// The second count of a controlled delivery.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReceiptWitnessDto {
    /// The draft's version counted; an edit after it needs a new count.
    pub receipt_version: i32,
    pub witnessed_by: Uuid,
    pub witnessed_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub witnessed_at: OffsetDateTime,
}

impl ReceiptWitnessDto {
    pub fn named(w: ReceiptWitness, names: &Names) -> Self {
        Self {
            receipt_version: w.receipt_version,
            witnessed_by: w.witnessed_by.as_uuid(),
            witnessed_by_name: names.user(w.witnessed_by),
            witnessed_at: w.witnessed_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WitnessRequest {
    /// The draft's version as counted.
    pub version: i32,
}

/// Sign a release or rejection with the QA checklist (plan 11.1 step 3), for a second person.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct QualityReviewRequest {
    pub line_no: i16,
    /// `release` or `reject`.
    pub outcome: QualityOutcomeDto,
    /// `quarantine` (the default) or `on_hold`.
    pub from_bucket: Option<StockBucketDto>,
    #[schema(example = 10)]
    pub quantity: u64,
    /// The receipt line's unit when absent.
    pub unit_code: Option<String>,
    /// Required for a rejection.
    pub reason: Option<String>,
    pub damage_ok: bool,
    pub paperwork_ok: bool,
    pub supplier_licence_ok: bool,
    pub recall_checked: bool,
    /// `pass` or `fail`; a cold-chain product is released only with `pass`.
    pub cold_logger: Option<String>,
    /// As read off the logger, e.g. "2.4-6.8 °C".
    pub cold_reading: Option<String>,
}

impl From<&QualityReviewRequest> for ReviewInput {
    fn from(r: &QualityReviewRequest) -> Self {
        Self {
            line_no: r.line_no,
            outcome: match r.outcome {
                QualityOutcomeDto::Release => "release",
                QualityOutcomeDto::Reject => "reject",
                QualityOutcomeDto::Hold => "hold",
            }
            .into(),
            from_bucket: r.from_bucket.map(|b| {
                medina_domain::inventory::StockBucket::from(b)
                    .as_str()
                    .to_owned()
            }),
            quantity: r.quantity,
            unit_code: r.unit_code.clone(),
            reason: r.reason.clone(),
            damage_ok: r.damage_ok,
            paperwork_ok: r.paperwork_ok,
            supplier_licence_ok: r.supplier_licence_ok,
            recall_checked: r.recall_checked,
            cold_logger: r.cold_logger.clone(),
            cold_reading: r.cold_reading.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CloseReviewRequest {
    pub version: i32,
    /// Required to refuse.
    pub note: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct QualityReviewDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub goods_receipt_id: Uuid,
    pub receipt_number: i64,
    pub receipt_line_no: i16,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub lot_number: String,
    pub outcome: QualityOutcomeDto,
    pub from_bucket: StockBucketDto,
    pub quantity: i64,
    pub unit_code: String,
    pub base_quantity: i64,
    pub reason: Option<String>,
    pub damage_ok: bool,
    pub paperwork_ok: bool,
    pub supplier_licence_ok: bool,
    pub recall_checked: bool,
    pub cold_logger: Option<String>,
    pub cold_reading: Option<String>,
    /// `pending`, `confirmed`, `refused` or `withdrawn`.
    pub status: String,
    pub reviewed_by: Uuid,
    pub reviewed_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub reviewed_at: OffsetDateTime,
    pub closed_by: Option<Uuid>,
    pub closed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub closed_at: Option<OffsetDateTime>,
    pub close_note: Option<String>,
    pub decision_id: Option<Uuid>,
    pub version: i32,
}

impl QualityReviewDto {
    pub fn named(v: QualityReview, names: &Names) -> Self {
        let (stock_code, sku_label) = names.sku(v.sku_id);
        Self {
            id: v.id.as_uuid(),
            branch_id: v.branch_id.as_uuid(),
            goods_receipt_id: v.goods_receipt_id.as_uuid(),
            receipt_number: v.receipt_number,
            receipt_line_no: v.receipt_line_no,
            sku_id: v.sku_id.as_uuid(),
            stock_code,
            sku_label,
            lot_number: v.lot_number,
            outcome: v.outcome.into(),
            from_bucket: v.from_bucket.into(),
            quantity: v.quantity,
            unit_code: v.unit_code,
            base_quantity: v.base_quantity,
            reason: v.reason,
            damage_ok: v.checklist.damage_ok,
            paperwork_ok: v.checklist.paperwork_ok,
            supplier_licence_ok: v.checklist.supplier_licence_ok,
            recall_checked: v.checklist.recall_checked,
            cold_logger: v.checklist.cold_logger,
            cold_reading: v.checklist.cold_reading,
            status: v.status.as_str().into(),
            reviewed_by: v.reviewed_by.as_uuid(),
            reviewed_by_name: names.user(v.reviewed_by),
            reviewed_at: v.reviewed_at,
            closed_by: v.closed_by.map(|u| u.as_uuid()),
            closed_by_name: names.user_opt(v.closed_by),
            closed_at: v.closed_at,
            close_note: v.close_note,
            decision_id: v.decision_id.map(|d| d.as_uuid()),
            version: v.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct QualityReviewList {
    pub items: Vec<QualityReviewDto>,
}

/// A receipt line waiting for QA.
#[derive(Debug, Serialize, ToSchema)]
pub struct QueueLineDto {
    pub goods_receipt_id: Uuid,
    pub receipt_number: i64,
    pub purchase_order_id: Uuid,
    pub branch_id: Uuid,
    pub location_id: Uuid,
    pub location_code: String,
    pub received_on: String,
    pub line_no: i16,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub unit_code: String,
    pub lot_number: String,
    pub expires_on: String,
    pub received_base_quantity: i64,
    pub in_quarantine_base_quantity: i64,
    pub on_hold_base_quantity: i64,
    pub cold_chain: bool,
    pub controlled: Option<bool>,
    /// The short-expiry exception: `open`, `accept` or `return_to_supplier`.
    pub short_expiry: Option<String>,
    pub created_by: Uuid,
    pub posted_by: Option<Uuid>,
    pub received_by_name: String,
    pub pending: Vec<QualityReviewDto>,
}

impl QueueLineDto {
    pub fn named(q: QueueLine, names: &Names) -> Self {
        let (stock_code, sku_label) = names.sku(q.sku_id);
        Self {
            goods_receipt_id: q.goods_receipt_id.as_uuid(),
            receipt_number: q.receipt_number,
            purchase_order_id: q.purchase_order_id.as_uuid(),
            branch_id: q.branch_id.as_uuid(),
            location_id: q.location_id.as_uuid(),
            location_code: names.location(q.location_id).code,
            received_on: q.received_on.to_string(),
            line_no: q.line_no,
            sku_id: q.sku_id.as_uuid(),
            stock_code,
            sku_label,
            unit_code: q.unit_code,
            lot_number: q.lot_number,
            expires_on: q.expires_on.to_string(),
            received_base_quantity: q.received_base_quantity,
            in_quarantine_base_quantity: q.in_quarantine_base_quantity,
            on_hold_base_quantity: q.on_hold_base_quantity,
            cold_chain: q.cold_chain,
            controlled: q.controlled,
            short_expiry: q.short_expiry,
            created_by: q.created_by.as_uuid(),
            posted_by: q.posted_by.map(|u| u.as_uuid()),
            received_by_name: names.user(q.posted_by.unwrap_or(q.created_by)),
            pending: q
                .pending
                .into_iter()
                .map(|v| QualityReviewDto::named(v, names))
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct QualityQueue {
    pub items: Vec<QueueLineDto>,
}

/// Report damage or a temperature problem on a receipt.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportExceptionRequest {
    /// `damaged` or `temperature`.
    pub kind: String,
    /// The receipt line; required for `damaged`.
    pub line_no: Option<i16>,
    pub quantity: Option<i64>,
    /// What is wrong, 1-1000 characters.
    pub note: String,
    /// Where the photo is kept (plan 11.6: damaged, with a photo).
    pub photo_ref: Option<String>,
    /// Where the goods were put aside (`UNEX`).
    pub location_id: Option<Uuid>,
}

impl From<&ReportExceptionRequest> for ExceptionInput {
    fn from(r: &ReportExceptionRequest) -> Self {
        Self {
            line_no: r.line_no,
            kind: r.kind.clone(),
            quantity: r.quantity,
            note: Some(r.note.clone()),
            photo_ref: r.photo_ref.clone(),
            location_id: r.location_id.map(LocationId::from_uuid),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ResolveExceptionRequest {
    pub version: i32,
    /// `return_to_supplier`, `accept`, `order_amended` or `destroy`; a short-dated lot is
    /// accepted or returned.
    pub resolution: String,
    pub note: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReceivingExceptionDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub purchase_order_id: Uuid,
    pub goods_receipt_id: Option<Uuid>,
    pub receipt_line_no: Option<i16>,
    /// `unknown_item`, `not_on_order`, `over_delivery`, `damaged`, `short_expiry` or
    /// `temperature`.
    pub kind: String,
    pub raw: Option<String>,
    pub gtin: Option<String>,
    pub sku_id: Option<Uuid>,
    pub stock_code: Option<String>,
    pub sku_label: Option<String>,
    pub lot_number: Option<String>,
    pub expires_on: Option<String>,
    pub quantity: Option<i64>,
    pub unit_code: Option<String>,
    pub note: Option<String>,
    pub photo_ref: Option<String>,
    pub location_id: Option<Uuid>,
    /// `open` or `resolved`.
    pub status: String,
    pub resolution: Option<String>,
    pub resolution_note: Option<String>,
    pub resolved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub resolved_at: Option<OffsetDateTime>,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub version: i32,
}

impl ReceivingExceptionDto {
    pub fn named(x: ReceivingException, names: &Names) -> Self {
        let sku = x.sku_id.map(|s| names.sku(s));
        Self {
            id: x.id.as_uuid(),
            branch_id: x.branch_id.as_uuid(),
            purchase_order_id: x.purchase_order_id.as_uuid(),
            goods_receipt_id: x.goods_receipt_id.map(|r| r.as_uuid()),
            receipt_line_no: x.receipt_line_no,
            kind: x.kind.as_str().into(),
            raw: x.raw,
            gtin: x.gtin,
            sku_id: x.sku_id.map(|s| s.as_uuid()),
            stock_code: sku.as_ref().map(|s| s.0.clone()),
            sku_label: sku.map(|s| s.1),
            lot_number: x.lot_number,
            expires_on: x.expires_on.map(|d| d.to_string()),
            quantity: x.quantity,
            unit_code: x.unit_code,
            note: x.note,
            photo_ref: x.photo_ref,
            location_id: x.location_id.map(|l| l.as_uuid()),
            status: x.status,
            resolution: x.resolution.map(|r| r.as_str().into()),
            resolution_note: x.resolution_note,
            resolved_by_name: names.user_opt(x.resolved_by),
            resolved_at: x.resolved_at,
            created_by_name: names.user(x.created_by),
            created_at: x.created_at,
            version: x.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReceivingExceptionList {
    pub items: Vec<ReceivingExceptionDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LineProductDto {
    pub line_no: i16,
    pub cold_chain: bool,
    pub controlled: bool,
}

/// What the receipt page shows of receiving, quarantine and QA.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReceivingStateDto {
    /// The site runs the Phase 4 flow: two people release, scans, pallets, the controlled
    /// count.
    pub receiving_qa: bool,
    pub lines: Vec<LineProductDto>,
    pub witness: Option<ReceiptWitnessDto>,
    pub handling_units: Vec<HandlingUnitDto>,
    pub exceptions: Vec<ReceivingExceptionDto>,
    pub reviews: Vec<QualityReviewDto>,
}

impl ReceivingStateDto {
    pub fn named(s: ReceivingState, names: &Names) -> Self {
        Self {
            receiving_qa: s.receiving_qa,
            lines: s
                .lines
                .into_iter()
                .map(|l| LineProductDto {
                    line_no: l.line_no,
                    cold_chain: l.cold_chain,
                    controlled: l.controlled,
                })
                .collect(),
            witness: s.witness.map(|w| ReceiptWitnessDto::named(w, names)),
            handling_units: s
                .handling_units
                .into_iter()
                .map(|h| HandlingUnitDto::named(h, names))
                .collect(),
            exceptions: s
                .exceptions
                .into_iter()
                .map(|x| ReceivingExceptionDto::named(x, names))
                .collect(),
            reviews: s
                .reviews
                .into_iter()
                .map(|v| QualityReviewDto::named(v, names))
                .collect(),
        }
    }
}
