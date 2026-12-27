//! Goods receipt shapes (increment 7.3, ADR 0013), with quality decisions (7.4).

use medina_application::ports::names::Names;
use medina_application::ports::receiving::{
    GoodsReceipt, LandedCharge, QualityDecision, ReceiptLine, ReceiptLineCost,
};
use medina_application::receiving::{
    LandedCostInput, QualityInput, ReceiptEdit, ReceiptInput, ReceiptLineInput,
};
use medina_domain::costing::LandedCostKind;
use medina_domain::inventory::{ExpiryPrecision, StockBucket};
use medina_domain::procurement::quality::QualityOutcome;
use medina_domain::procurement::receipt::ReceiptStatus;
use medina_domain::shared::ids::{LocationId, PurchaseOrderId};
use serde::{Deserialize, Deserializer, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::inventory::StockBucketDto;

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
    /// The supplier's invoice price per order unit, KES excluding VAT and net of discounts,
    /// whole cents. Leave out to use the order line's agreed price; required when the order
    /// line has none (`COST_UNKNOWN` at posting).
    #[serde(default)]
    #[schema(example = "1250.00")]
    pub unit_price: Option<String>,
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
            unit_price: l.unit_price.clone(),
        }
    }
}

/// What an extra landed cost was for. Storage is never a landed cost (IAS 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LandedCostKindDto {
    Freight,
    /// Import duty.
    Duty,
    /// Import declaration fee.
    Idf,
    /// Railway development levy.
    Rdl,
    /// Clearing and forwarding.
    Clearing,
    Other,
}

impl From<LandedCostKind> for LandedCostKindDto {
    fn from(k: LandedCostKind) -> Self {
        match k {
            LandedCostKind::Freight => Self::Freight,
            LandedCostKind::Duty => Self::Duty,
            LandedCostKind::Idf => Self::Idf,
            LandedCostKind::Rdl => Self::Rdl,
            LandedCostKind::Clearing => Self::Clearing,
            LandedCostKind::Other => Self::Other,
        }
    }
}

impl From<LandedCostKindDto> for LandedCostKind {
    fn from(k: LandedCostKindDto) -> Self {
        match k {
            LandedCostKindDto::Freight => Self::Freight,
            LandedCostKindDto::Duty => Self::Duty,
            LandedCostKindDto::Idf => Self::Idf,
            LandedCostKindDto::Rdl => Self::Rdl,
            LandedCostKindDto::Clearing => Self::Clearing,
            LandedCostKindDto::Other => Self::Other,
        }
    }
}

/// An extra cost of bringing the goods in, spread over the lines by value when the receipt
/// posts.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LandedCostRequest {
    pub kind: LandedCostKindDto,
    /// KES excluding recoverable VAT, whole cents, above zero.
    #[schema(example = "3500.00")]
    pub amount: String,
    /// 1-200 characters.
    #[schema(example = "Transport from Mombasa")]
    pub description: Option<String>,
    /// The VAT the supplier charged on it, whole cents. Claimed back for taxed goods, added to
    /// the cost of exempt ones.
    #[schema(example = "560.00")]
    pub vat_amount: Option<String>,
}

impl From<&LandedCostRequest> for LandedCostInput {
    fn from(c: &LandedCostRequest) -> Self {
        Self {
            kind: LandedCostKind::from(c.kind).as_str().into(),
            amount: c.amount.clone(),
            description: c.description.clone(),
            vat_amount: c.vat_amount.clone(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LandedCostDto {
    pub kind: LandedCostKindDto,
    /// KES, 2 places.
    #[schema(example = "3500.00")]
    pub amount: String,
    pub description: Option<String>,
    pub vat_amount: Option<String>,
}

impl From<LandedCharge> for LandedCostDto {
    fn from(c: LandedCharge) -> Self {
        Self {
            kind: c.kind.into(),
            amount: format!("{:.2}", c.amount),
            vat_amount: c.vat_amount.map(|v| format!("{v:.2}")),
            description: c.description,
        }
    }
}

/// What a posted line cost, landed (BD-07). Written once, when the receipt posted.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReceiptLineCostDto {
    /// Ordered plus bonus, in the SKU's base unit.
    pub base_quantity: i64,
    /// KES per order unit, excluding VAT; absent on free goods alone.
    pub unit_price: Option<String>,
    /// `receipt` (invoice price entered on the receipt), `order` (the order's agreed price)
    /// or `none` (free goods alone).
    #[schema(example = "order")]
    pub price_source: String,
    /// Ordered quantity × unit price, KES; free goods add nothing.
    #[schema(example = "7500.00")]
    pub goods_value: String,
    /// This line's share of the landed costs, by value, KES.
    #[schema(example = "350.00")]
    pub charges: String,
    /// The VAT on the landed costs this line carries as cost (exempt or unclassified goods).
    #[schema(example = "0.00")]
    pub unrecoverable_vat: String,
    /// `goods_value + charges + unrecoverable_vat`, KES.
    #[schema(example = "7850.00")]
    pub landed_value: String,
    /// `landed_value / base_quantity`: KES per base unit, 6 places (round only to show).
    #[schema(example = "37.380952")]
    pub unit_cost: String,
}

impl From<ReceiptLineCost> for ReceiptLineCostDto {
    fn from(c: ReceiptLineCost) -> Self {
        Self {
            base_quantity: c.base_quantity,
            unit_price: c.unit_price.map(|p| format!("{p:.2}")),
            price_source: c.price_source,
            goods_value: format!("{:.2}", c.goods_value),
            charges: format!("{:.2}", c.charges),
            unrecoverable_vat: format!("{:.2}", c.unrecoverable_vat),
            landed_value: format!("{:.2}", c.landed_value),
            unit_cost: format!("{:.6}", c.unit_cost),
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
    /// Extra landed costs (freight, duty, IDF, RDL, clearing), at most 20.
    #[serde(default)]
    pub landed_costs: Vec<LandedCostRequest>,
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
            landed_costs: r.landed_costs.iter().map(Into::into).collect(),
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
    /// Replaces every landed cost; `[]` removes them.
    pub landed_costs: Option<Vec<LandedCostRequest>>,
}

impl From<&GoodsReceiptPatch> for ReceiptEdit {
    fn from(p: &GoodsReceiptPatch) -> Self {
        Self {
            location_id: p.location_id.map(LocationId::from_uuid),
            supplier_document: p.supplier_document.clone(),
            received_on: p.received_on.clone(),
            notes: p.notes.clone(),
            lines: p.lines.as_ref().map(|l| l.iter().map(Into::into).collect()),
            landed_costs: p
                .landed_costs
                .as_ref()
                .map(|c| c.iter().map(Into::into).collect()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReceiptLineDto {
    pub line_no: i16,
    pub order_line_no: i16,
    pub sku_id: Uuid,
    #[schema(example = "SKU-000004")]
    pub stock_code: String,
    pub sku_label: String,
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
    /// The invoice price per order unit entered on the receipt, KES; absent when the order
    /// line's price applies.
    pub unit_price: Option<String>,
    /// The ledger batch, once posted.
    pub batch_id: Option<Uuid>,
    /// The landed cost, once posted.
    pub cost: Option<ReceiptLineCostDto>,
    /// What the line put into quarantine, in the SKU's base unit (ordered plus bonus); 0
    /// until posted.
    pub received_base_quantity: i64,
    /// Released to `available`, in base units.
    pub released_base_quantity: i64,
    /// Held as `on_hold`, `damaged` or `expired`, in base units.
    pub held_base_quantity: i64,
    /// Rejected, in base units.
    pub rejected_base_quantity: i64,
    /// On hold and still to be released or rejected, in base units.
    pub on_hold_base_quantity: i64,
    /// Still in quarantine from this line, waiting for a release, hold or rejection.
    pub undecided_base_quantity: i64,
}

impl ReceiptLineDto {
    fn named(l: ReceiptLine, names: &Names) -> Self {
        let undecided = l.undecided_base_quantity();
        let (stock_code, sku_label) = names.sku(l.sku_id);
        Self {
            stock_code,
            sku_label,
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
            unit_price: l.unit_price.map(|p| format!("{p:.2}")),
            batch_id: l.batch_id.map(|b| b.as_uuid()),
            cost: l.cost.map(Into::into),
            received_base_quantity: l.received_base_quantity,
            released_base_quantity: l.released_base_quantity,
            held_base_quantity: l.held_base_quantity,
            rejected_base_quantity: l.rejected_base_quantity,
            on_hold_base_quantity: l.on_hold_base_quantity,
            undecided_base_quantity: undecided,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GoodsReceiptDto {
    pub id: Uuid,
    /// Per organization, from 1, without gaps.
    pub number: i64,
    pub purchase_order_id: Uuid,
    pub purchase_order_number: i64,
    /// The order's supplier.
    pub supplier_id: Uuid,
    pub supplier_code: String,
    pub supplier_name: String,
    /// The order's receiving site.
    pub branch_id: Uuid,
    pub location_id: Uuid,
    pub location_code: String,
    pub location_name: String,
    pub supplier_document: String,
    pub received_on: String,
    pub notes: Option<String>,
    pub status: ReceiptStatusDto,
    pub lines: Vec<ReceiptLineDto>,
    /// Extra landed costs, spread over the lines by value when the receipt posts.
    pub landed_costs: Vec<LandedCostDto>,
    /// The ledger posting that put the goods into quarantine.
    pub posting_id: Option<Uuid>,
    pub posted_by: Option<Uuid>,
    /// Display names of the people in the `*_by` fields.
    pub posted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub posted_at: Option<OffsetDateTime>,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: Uuid,
    pub updated_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Send back as `expected_version` when editing.
    pub version: i32,
}

impl GoodsReceiptDto {
    /// `names` from `medina_application::names::for_receipts`.
    pub fn named(r: GoodsReceipt, names: &Names) -> Self {
        let order = names.order(r.purchase_order_id).cloned();
        let supplier = order
            .as_ref()
            .map(|o| names.supplier(o.supplier_id))
            .unwrap_or_default();
        let location = names.location(r.location_id);
        Self {
            id: r.id.as_uuid(),
            number: r.number,
            purchase_order_id: r.purchase_order_id.as_uuid(),
            purchase_order_number: order.as_ref().map_or(0, |o| o.number),
            supplier_id: order.map_or(Uuid::nil(), |o| o.supplier_id.as_uuid()),
            supplier_code: supplier.code,
            supplier_name: supplier.name,
            branch_id: r.branch_id.as_uuid(),
            location_id: r.location_id.as_uuid(),
            location_code: location.code,
            location_name: location.name,
            supplier_document: r.supplier_document,
            received_on: r.received_on.to_string(),
            notes: r.notes,
            status: r.status.into(),
            lines: r
                .lines
                .into_iter()
                .map(|l| ReceiptLineDto::named(l, names))
                .collect(),
            landed_costs: r.landed_costs.into_iter().map(Into::into).collect(),
            posting_id: r.posting_id.map(|p| p.as_uuid()),
            posted_by: r.posted_by.map(|u| u.as_uuid()),
            posted_by_name: names.user_opt(r.posted_by),
            posted_at: r.posted_at,
            created_by: r.created_by.as_uuid(),
            created_by_name: names.user(r.created_by),
            created_at: r.created_at,
            updated_by: r.updated_by.as_uuid(),
            updated_by_name: names.user(r.updated_by),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum QualityOutcomeDto {
    /// To `available`: sellable once not expired.
    Release,
    /// To `on_hold`, `damaged` or `expired`, with a reason.
    Hold,
    /// To `rejected`, with a reason: out only by destruction or return to the supplier.
    Reject,
}

impl From<QualityOutcome> for QualityOutcomeDto {
    fn from(o: QualityOutcome) -> Self {
        match o {
            QualityOutcome::Release => Self::Release,
            QualityOutcome::Hold => Self::Hold,
            QualityOutcome::Reject => Self::Reject,
        }
    }
}

impl QualityOutcomeDto {
    fn as_str(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Hold => "hold",
            Self::Reject => "reject",
        }
    }
}

fn bucket_text(b: StockBucketDto) -> &'static str {
    StockBucket::from(b).as_str()
}

/// Release or hold part of a posted receipt line.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct QualityDecisionRequest {
    pub outcome: QualityOutcomeDto,
    /// How many, in `unit_code`.
    #[schema(example = 4)]
    pub quantity: u64,
    /// The receipt line's unit when absent; any approved unit of the SKU, or its base unit
    /// (for part of a pack).
    #[schema(example = "box")]
    pub unit_code: Option<String>,
    /// For a hold: `damaged` (the default), `on_hold`, or `expired` for a batch that has
    /// expired.
    pub bucket: Option<StockBucketDto>,
    /// Required for a hold or a rejection, 1-500 characters.
    #[schema(example = "Crushed carton")]
    pub reason: Option<String>,
    /// `quarantine` (the default), or `on_hold` to release or reject stock held earlier.
    pub from_bucket: Option<StockBucketDto>,
}

impl From<&QualityDecisionRequest> for QualityInput {
    fn from(r: &QualityDecisionRequest) -> Self {
        Self {
            outcome: r.outcome.as_str().into(),
            quantity: r.quantity,
            unit_code: r.unit_code.clone(),
            bucket: r.bucket.map(|b| bucket_text(b).into()),
            reason: r.reason.clone(),
            from_bucket: r.from_bucket.map(|b| bucket_text(b).into()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct QualityDecisionDto {
    pub id: Uuid,
    pub goods_receipt_id: Uuid,
    pub receipt_line_no: i16,
    pub branch_id: Uuid,
    pub outcome: QualityOutcomeDto,
    /// Where the stock came from: `quarantine`, or `on_hold`.
    pub from_bucket: StockBucketDto,
    /// Where the stock went.
    pub bucket: StockBucketDto,
    pub quantity: i64,
    pub unit_code: String,
    pub base_quantity: i64,
    pub reason: Option<String>,
    /// The ledger bucket move.
    pub posting_id: Uuid,
    pub decided_by: Uuid,
    pub decided_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub decided_at: OffsetDateTime,
    /// The review a second person confirmed (warehouse Phase 4), if any.
    pub review_id: Option<Uuid>,
}

impl QualityDecisionDto {
    /// `names` from `medina_application::names::for_decisions`.
    pub fn named(d: QualityDecision, names: &Names) -> Self {
        Self {
            decided_by_name: names.user(d.decided_by),
            id: d.id.as_uuid(),
            goods_receipt_id: d.goods_receipt_id.as_uuid(),
            receipt_line_no: d.receipt_line_no,
            branch_id: d.branch_id.as_uuid(),
            outcome: d.outcome.into(),
            from_bucket: d.from_bucket.into(),
            bucket: d.bucket.into(),
            quantity: d.quantity,
            unit_code: d.unit_code,
            base_quantity: d.base_quantity,
            reason: d.reason,
            posting_id: d.posting_id.as_uuid(),
            decided_by: d.decided_by.as_uuid(),
            decided_at: d.decided_at,
            review_id: d.review_id.map(|r| r.as_uuid()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct QualityDecisionList {
    /// Oldest first.
    pub items: Vec<QualityDecisionDto>,
}
