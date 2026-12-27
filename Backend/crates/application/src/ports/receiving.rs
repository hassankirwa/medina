//! Goods receipt store (increment 7.3, ADR 0013), with quality release and hold (7.4).

use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::costing::LandedCostKind;
use medina_domain::inventory::{Expiry, ExpiryPrecision, LotNumber, StockBucket};
use medina_domain::procurement::quality::QualityOutcome;
use medina_domain::procurement::receipt::ReceiptStatus;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BatchId, BranchId, GoodsReceiptId, LocationId, OrganizationId, PostingId, PurchaseOrderId,
    QualityDecisionId, QualityReviewId, SkuId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;
use crate::ports::decimal_text;

/// An extra landed cost of a receipt (freight, duty, IDF, RDL, clearing), KES ex-VAT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LandedCharge {
    pub kind: LandedCostKind,
    #[serde(with = "decimal_text")]
    pub amount: Decimal,
    pub description: Option<String>,
    /// The VAT charged on it, if any. Claimed back for taxed goods; part of the cost of exempt
    /// ones (plan `finance-revision` 10B).
    #[serde(default, with = "decimal_text::option")]
    pub vat_amount: Option<Decimal>,
}

/// What a posted receipt line cost, landed (BD-07). Recorded once, when the receipt posts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptLineCost {
    /// Ordered plus bonus, base units.
    pub base_quantity: i64,
    /// Per order unit, VAT-exclusive, net of discounts; `None` on free goods alone.
    #[serde(with = "decimal_text::option")]
    pub unit_price: Option<Decimal>,
    /// `receipt` (the invoice price entered on the receipt), `order` (the order line's
    /// agreed price) or `none` (free goods alone).
    pub price_source: String,
    /// Ordered quantity × unit price; bonus is free.
    #[serde(with = "decimal_text")]
    pub goods_value: Decimal,
    /// This line's share of the receipt's landed costs, by value.
    #[serde(with = "decimal_text")]
    pub charges: Decimal,
    /// This line's share of the VAT on the landed costs that cannot be claimed back (its
    /// goods are exempt or have no approved VAT class).
    #[serde(default, with = "decimal_text")]
    pub unrecoverable_vat: Decimal,
    #[serde(with = "decimal_text")]
    pub landed_value: Decimal,
    /// Per base unit, 6 places.
    #[serde(with = "decimal_text")]
    pub unit_cost: Decimal,
}

/// What arrived for one order line, of one lot, in the order line's unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptLine {
    pub line_no: i16,
    pub order_line_no: i16,
    pub sku_id: SkuId,
    /// The order line's unit.
    pub unit_code: String,
    /// Ordered goods received.
    pub quantity: i64,
    /// The supplier's free goods; never counted against the order.
    pub bonus_quantity: i64,
    pub lot_number: String,
    pub expires_on: Date,
    pub expiry_precision: ExpiryPrecision,
    pub manufactured_on: Option<Date>,
    /// The invoice price per order unit, when entered on the receipt; the order line's
    /// price is used otherwise.
    #[serde(default, with = "decimal_text::option")]
    pub unit_price: Option<Decimal>,
    /// The ledger batch, once posted.
    pub batch_id: Option<BatchId>,
    /// Its landed cost, once posted.
    #[serde(default)]
    pub cost: Option<ReceiptLineCost>,
    /// What the line put into quarantine, in base units (ordered plus bonus); 0 until posted.
    #[serde(default)]
    pub received_base_quantity: i64,
    /// Released to `available` so far (from quarantine or from hold), in base units.
    #[serde(default)]
    pub released_base_quantity: i64,
    /// Held as `on_hold`, `damaged` or `expired` so far, in base units.
    #[serde(default)]
    pub held_base_quantity: i64,
    /// Rejected so far (from quarantine or from hold), in base units.
    #[serde(default)]
    pub rejected_base_quantity: i64,
    /// Put on hold (`on_hold`) and not yet released or rejected, in base units.
    #[serde(default)]
    pub on_hold_base_quantity: i64,
    /// Still in quarantine from this line, waiting for a decision, in base units.
    #[serde(default)]
    pub in_quarantine_base_quantity: i64,
}

impl ReceiptLine {
    /// Still in quarantine from this line, waiting for a decision.
    pub fn undecided_base_quantity(&self) -> i64 {
        self.in_quarantine_base_quantity
    }
}

/// A verifier's release or hold of part of a posted receipt line: one ledger bucket move out
/// of quarantine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualityDecision {
    pub id: QualityDecisionId,
    pub goods_receipt_id: GoodsReceiptId,
    pub receipt_line_no: i16,
    pub branch_id: BranchId,
    pub outcome: QualityOutcome,
    /// `quarantine`, or `on_hold` for stock held earlier.
    #[serde(default = "quarantine")]
    pub from_bucket: StockBucket,
    /// `available` when released; `on_hold`, `damaged` or `expired` when held; `rejected`.
    pub bucket: StockBucket,
    pub quantity: i64,
    pub unit_code: String,
    pub base_quantity: i64,
    pub reason: Option<String>,
    pub posting_id: PostingId,
    pub decided_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub decided_at: OffsetDateTime,
    /// The review this decision confirmed (warehouse Phase 4), if any.
    #[serde(default)]
    pub review_id: Option<QualityReviewId>,
}

fn quarantine() -> StockBucket {
    StockBucket::Quarantine
}

/// A decision as checked by the application; the store checks it against the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewQualityDecision {
    pub receipt: GoodsReceiptId,
    pub line_no: i16,
    pub outcome: QualityOutcome,
    /// `quarantine`, or `on_hold` to decide on stock held earlier.
    pub from_bucket: StockBucket,
    pub bucket: StockBucket,
    pub quantity: i64,
    pub unit: UnitCode,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoodsReceipt {
    pub id: GoodsReceiptId,
    /// Per organization, from 1, without gaps.
    pub number: i64,
    pub purchase_order_id: PurchaseOrderId,
    /// The order's receiving site.
    pub branch_id: BranchId,
    /// Where the goods were put, in quarantine.
    pub location_id: LocationId,
    pub supplier_document: String,
    pub received_on: Date,
    pub notes: Option<String>,
    pub status: ReceiptStatus,
    pub lines: Vec<ReceiptLine>,
    /// Extra landed costs, spread over the lines by value when the receipt posts.
    #[serde(default)]
    pub landed_costs: Vec<LandedCharge>,
    pub posting_id: Option<PostingId>,
    pub posted_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub posted_at: Option<OffsetDateTime>,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub version: i32,
}

/// A line as checked by the application; the store checks it against the order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReceiptLine {
    pub order_line_no: i16,
    pub quantity: i64,
    pub bonus_quantity: i64,
    pub lot_number: LotNumber,
    pub expiry: Expiry,
    pub manufactured_on: Option<Date>,
    pub unit_price: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGoodsReceipt {
    pub order: PurchaseOrderId,
    pub location: LocationId,
    pub supplier_document: String,
    pub received_on: Date,
    pub notes: Option<String>,
    pub lines: Vec<NewReceiptLine>,
    pub landed_costs: Vec<LandedCharge>,
}

/// Changes to a draft; `None` leaves a field, `Some(None)` clears the notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReceiptChanges {
    pub location: Option<LocationId>,
    pub supplier_document: Option<String>,
    pub received_on: Option<Date>,
    pub notes: Option<Option<String>>,
    /// Replaces every line.
    pub lines: Option<Vec<NewReceiptLine>>,
    /// Replaces every landed cost.
    pub landed_costs: Option<Vec<LandedCharge>>,
}

impl ReceiptChanges {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReceiptFilter {
    pub order: Option<PurchaseOrderId>,
    pub status: Option<ReceiptStatus>,
    pub branch: Option<BranchId>,
    /// Posted receipts with stock still in quarantine (`true`), or with none left (`false`).
    pub awaiting_release: Option<bool>,
}

pub trait GoodsReceiptStore: Send + Sync {
    /// Against an issued or partly received order: the location is an active, non-transit
    /// location of its site, each line names one of its lines, nothing goes past what was
    /// ordered, and the date is not after today at the site.
    fn create_receipt(
        &self,
        meta: &CommandMeta,
        new: &NewGoodsReceipt,
    ) -> impl Future<Output = AppResult<GoodsReceipt>> + Send;

    /// Only a draft, checked as when created.
    fn update_receipt(
        &self,
        meta: &CommandMeta,
        id: GoodsReceiptId,
        expected_version: i32,
        changes: &ReceiptChanges,
    ) -> impl Future<Output = AppResult<GoodsReceipt>> + Send;

    /// In one transaction, under a lock on the order: re-check the order and every line,
    /// post one ledger receipt into quarantine, cost every line (`COST_UNKNOWN` without a
    /// price) and move each SKU's weighted-average cost under a lock on it, add the
    /// quantities to the order lines, move the order's status, and mark the receipt posted.
    fn post_receipt(
        &self,
        meta: &CommandMeta,
        id: GoodsReceiptId,
    ) -> impl Future<Output = AppResult<GoodsReceipt>> + Send;

    fn get_receipt(
        &self,
        organization: OrganizationId,
        id: GoodsReceiptId,
    ) -> impl Future<Output = AppResult<Option<GoodsReceipt>>> + Send;

    /// Newest first.
    fn list_receipts(
        &self,
        organization: OrganizationId,
        filter: &ReceiptFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<GoodsReceipt>>> + Send;

    /// In one transaction, under a lock on the receipt: the receipt is posted, the verifier
    /// did not post it, the line still has the quantity in quarantine; post one bucket move
    /// out of quarantine and record the decision.
    fn decide_quality(
        &self,
        meta: &CommandMeta,
        new: &NewQualityDecision,
    ) -> impl Future<Output = AppResult<QualityDecision>> + Send;

    /// A receipt's decisions, oldest first.
    fn list_decisions(
        &self,
        organization: OrganizationId,
        receipt: GoodsReceiptId,
    ) -> impl Future<Output = AppResult<Vec<QualityDecision>>> + Send;
}
