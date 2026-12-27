//! Receiving, quarantine and QA store (warehouse plan Phase 4): scanning deliveries against a
//! draft receipt, pallets by SSCC, the two-person count of controlled deliveries, QA reviews
//! a second person confirms, receiving exceptions and the QA queue.

use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::StockBucket;
use medina_domain::procurement::quality::QualityOutcome;
use medina_domain::procurement::receiving_qa::{
    Checklist, ExceptionKind, ExceptionResolution, HandlingUnitKind, ReviewStatus,
};
use medina_domain::scanning::ScanEntry;
use medina_domain::shared::ids::{
    BranchId, GoodsReceiptId, HandlingUnitId, LocationId, OrganizationId, PurchaseOrderId,
    QualityDecisionId, QualityReviewId, ReceivingExceptionId, SkuId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;
use crate::ports::receiving::GoodsReceipt;

/// One lot of an order line on a pallet or case, in the order line's unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandlingUnitContent {
    pub line_no: i16,
    pub order_line_no: i16,
    pub sku_id: SkuId,
    pub unit_code: String,
    pub lot_number: String,
    pub expires_on: Date,
    pub quantity: i64,
    pub serials: Vec<String>,
}

/// A pallet or case by its SSCC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandlingUnit {
    pub id: HandlingUnitId,
    pub branch_id: BranchId,
    pub sscc: String,
    pub kind: HandlingUnitKind,
    /// `supplier` (scanned as it came) or `medina`.
    pub issuer: String,
    /// `receiving`, `received` or `emptied`.
    pub status: String,
    pub goods_receipt_id: Option<GoodsReceiptId>,
    pub location_id: Option<LocationId>,
    pub contents: Vec<HandlingUnitContent>,
    pub version: i32,
}

/// One scan at receiving, against a draft receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveScan {
    pub receipt: GoodsReceiptId,
    pub raw: String,
    pub entry: ScanEntry,
    pub device: Option<String>,
    /// The open pallet the case goes onto, if any.
    pub handling_unit: Option<HandlingUnitId>,
    /// How many of the scanned unit (AI 37 or 30 when the code carries it, otherwise 1).
    pub count: Option<i64>,
    /// Unit size, for a bare SSCC: `pallet` (the default) or `case`.
    pub unit_kind: Option<HandlingUnitKind>,
}

/// What a receiving scan did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiveScanResult {
    pub scan_id: Uuid,
    /// `accepted` or `refused`.
    pub result: String,
    pub refusal_code: Option<String>,
    pub refusal_message: Option<String>,
    /// `pallet` (an SSCC opened or found) or `item` (cases or packs added to a line).
    pub kind: String,
    pub handling_unit_id: Option<HandlingUnitId>,
    pub sscc: Option<String>,
    pub sku_id: Option<SkuId>,
    pub gtin: Option<String>,
    pub lot_number: Option<String>,
    pub expires_on: Option<Date>,
    /// Added to the receipt line, in the order line's unit.
    pub quantity: Option<i64>,
    pub order_line_no: Option<i16>,
    /// The exception the scan raised for buying, if any.
    pub exception_id: Option<ReceivingExceptionId>,
    /// The receipt as it now stands.
    pub receipt: Option<GoodsReceipt>,
}

/// The second person's count of a controlled delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptWitness {
    pub goods_receipt_id: GoodsReceiptId,
    /// The draft's version when counted; a later edit needs a new count.
    pub receipt_version: i32,
    pub witnessed_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub witnessed_at: OffsetDateTime,
}

/// The checklist as signed, with the logger reading as typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedChecklist {
    pub damage_ok: bool,
    pub paperwork_ok: bool,
    pub supplier_licence_ok: bool,
    pub recall_checked: bool,
    /// `pass` or `fail`.
    pub cold_logger: Option<String>,
    pub cold_reading: Option<String>,
}

/// A release or rejection one person signed, for a second to confirm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualityReview {
    pub id: QualityReviewId,
    pub branch_id: BranchId,
    pub goods_receipt_id: GoodsReceiptId,
    pub receipt_number: i64,
    pub receipt_line_no: i16,
    pub sku_id: SkuId,
    pub lot_number: String,
    pub outcome: QualityOutcome,
    pub from_bucket: StockBucket,
    pub quantity: i64,
    pub unit_code: String,
    pub base_quantity: i64,
    pub reason: Option<String>,
    pub checklist: SignedChecklist,
    pub status: ReviewStatus,
    pub reviewed_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub reviewed_at: OffsetDateTime,
    pub closed_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub closed_at: Option<OffsetDateTime>,
    pub close_note: Option<String>,
    pub decision_id: Option<QualityDecisionId>,
    pub version: i32,
}

/// A review as checked by the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewQualityReview {
    pub receipt: GoodsReceiptId,
    pub line_no: i16,
    pub outcome: QualityOutcome,
    pub from_bucket: StockBucket,
    pub quantity: i64,
    pub unit: UnitCode,
    pub reason: Option<String>,
    pub checklist: Checklist,
    pub cold_reading: Option<String>,
}

/// How a waiting review ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewClose {
    /// The second person agrees: the stock moves.
    Confirm,
    /// The second person does not agree, and says why.
    Refuse(String),
    /// The person who signed takes it back.
    Withdraw,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewFilter {
    pub receipt: Option<GoodsReceiptId>,
    pub branches: Option<Vec<BranchId>>,
    pub status: Option<ReviewStatus>,
}

/// Something wrong at receiving (plan 11.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivingException {
    pub id: ReceivingExceptionId,
    pub branch_id: BranchId,
    pub purchase_order_id: PurchaseOrderId,
    pub goods_receipt_id: Option<GoodsReceiptId>,
    pub receipt_line_no: Option<i16>,
    pub kind: ExceptionKind,
    pub raw: Option<String>,
    pub gtin: Option<String>,
    pub sku_id: Option<SkuId>,
    pub lot_number: Option<String>,
    pub expires_on: Option<Date>,
    pub quantity: Option<i64>,
    pub unit_code: Option<String>,
    pub note: Option<String>,
    pub photo_ref: Option<String>,
    pub location_id: Option<LocationId>,
    /// `open` or `resolved`.
    pub status: String,
    pub resolution: Option<ExceptionResolution>,
    pub resolution_note: Option<String>,
    pub resolved_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub resolved_at: Option<OffsetDateTime>,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub version: i32,
}

/// An exception reported by hand (damaged, temperature, or anything a scan could not raise).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReceivingException {
    pub receipt: GoodsReceiptId,
    pub line_no: Option<i16>,
    pub kind: ExceptionKind,
    pub quantity: Option<i64>,
    pub note: Option<String>,
    pub photo_ref: Option<String>,
    pub location: Option<LocationId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExceptionFilter {
    pub branches: Option<Vec<BranchId>>,
    pub receipt: Option<GoodsReceiptId>,
    pub open: Option<bool>,
}

/// One receipt line waiting for QA at a site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueLine {
    pub goods_receipt_id: GoodsReceiptId,
    pub receipt_number: i64,
    pub purchase_order_id: PurchaseOrderId,
    pub branch_id: BranchId,
    pub location_id: LocationId,
    pub received_on: Date,
    pub line_no: i16,
    pub sku_id: SkuId,
    pub unit_code: String,
    pub lot_number: String,
    pub expires_on: Date,
    pub received_base_quantity: i64,
    pub in_quarantine_base_quantity: i64,
    pub on_hold_base_quantity: i64,
    pub cold_chain: bool,
    /// `None` until the pharmacist decided.
    pub controlled: Option<bool>,
    /// The short-expiry exception, if any: `open`, or its resolution.
    pub short_expiry: Option<String>,
    pub created_by: UserId,
    pub posted_by: Option<UserId>,
    pub pending: Vec<QualityReview>,
}

/// A receipt line's product, as receiving and QA need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineProduct {
    pub line_no: i16,
    pub cold_chain: bool,
    pub controlled: bool,
}

/// What the receipt page shows of Phase 4.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivingState {
    /// The site runs the Phase 4 flow (`receiving_qa`).
    pub receiving_qa: bool,
    pub lines: Vec<LineProduct>,
    pub witness: Option<ReceiptWitness>,
    pub handling_units: Vec<HandlingUnit>,
    pub exceptions: Vec<ReceivingException>,
    pub reviews: Vec<QualityReview>,
}

pub trait ReceivingQaStore: Send + Sync {
    /// Each line's product: cold-chain, controlled.
    fn line_products(
        &self,
        organization: OrganizationId,
        receipt: GoodsReceiptId,
    ) -> impl Future<Output = AppResult<Vec<LineProduct>>> + Send;

    /// Whether the site runs the Phase 4 flow (`receiving_qa`).
    fn receiving_flag(
        &self,
        organization: OrganizationId,
        branch: BranchId,
    ) -> impl Future<Output = AppResult<bool>> + Send;

    /// One scan against a draft receipt, under its lock: an SSCC opens (or finds) a pallet;
    /// a case or pack adds to the line of its order line and lot (a new lot is a new line).
    /// Unknown products, products the order lacks and too many are refused and reported for
    /// buying; expired goods are refused. Every scan is logged; a replayed key returns it.
    fn receive_scan(
        &self,
        meta: &CommandMeta,
        scan: &ReceiveScan,
    ) -> impl Future<Output = AppResult<ReceiveScanResult>> + Send;

    fn handling_units(
        &self,
        organization: OrganizationId,
        receipt: GoodsReceiptId,
    ) -> impl Future<Output = AppResult<Vec<HandlingUnit>>> + Send;

    /// The second count of a draft, as it stands (`expected_version`).
    fn witness_receipt(
        &self,
        meta: &CommandMeta,
        receipt: GoodsReceiptId,
        expected_version: i32,
    ) -> impl Future<Output = AppResult<ReceiptWitness>> + Send;

    fn get_witness(
        &self,
        organization: OrganizationId,
        receipt: GoodsReceiptId,
    ) -> impl Future<Output = AppResult<Option<ReceiptWitness>>> + Send;

    /// Signs a release or rejection: the receipt posted, the signer neither drafted nor
    /// posted it, the checklist passed for a release, the quantity still there.
    fn review(
        &self,
        meta: &CommandMeta,
        new: &NewQualityReview,
    ) -> impl Future<Output = AppResult<QualityReview>> + Send;

    /// Confirms (posting the decision), refuses or withdraws a waiting review.
    fn close_review(
        &self,
        meta: &CommandMeta,
        id: QualityReviewId,
        expected_version: i32,
        close: &ReviewClose,
    ) -> impl Future<Output = AppResult<QualityReview>> + Send;

    fn get_review(
        &self,
        organization: OrganizationId,
        id: QualityReviewId,
    ) -> impl Future<Output = AppResult<Option<QualityReview>>> + Send;

    /// Newest first.
    fn reviews(
        &self,
        organization: OrganizationId,
        filter: &ReviewFilter,
    ) -> impl Future<Output = AppResult<Vec<QualityReview>>> + Send;

    /// Posted receipt lines with stock in quarantine or on hold, oldest receipt first.
    fn queue(
        &self,
        organization: OrganizationId,
        branches: Option<&[BranchId]>,
    ) -> impl Future<Output = AppResult<Vec<QueueLine>>> + Send;

    fn report_exception(
        &self,
        meta: &CommandMeta,
        new: &NewReceivingException,
    ) -> impl Future<Output = AppResult<ReceivingException>> + Send;

    fn resolve_exception(
        &self,
        meta: &CommandMeta,
        id: ReceivingExceptionId,
        expected_version: i32,
        resolution: ExceptionResolution,
        note: Option<String>,
    ) -> impl Future<Output = AppResult<ReceivingException>> + Send;

    fn get_exception(
        &self,
        organization: OrganizationId,
        id: ReceivingExceptionId,
    ) -> impl Future<Output = AppResult<Option<ReceivingException>>> + Send;

    /// Newest first.
    fn exceptions(
        &self,
        organization: OrganizationId,
        filter: &ExceptionFilter,
    ) -> impl Future<Output = AppResult<Vec<ReceivingException>>> + Send;
}
