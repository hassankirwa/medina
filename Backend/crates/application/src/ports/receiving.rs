//! Goods receipt store (increment 7.3, ADR 0013).

use medina_domain::inventory::{Expiry, ExpiryPrecision, LotNumber};
use medina_domain::procurement::receipt::ReceiptStatus;
use medina_domain::shared::ids::{
    BatchId, BranchId, GoodsReceiptId, LocationId, OrganizationId, PostingId, PurchaseOrderId,
    SkuId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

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
    /// The ledger batch, once posted.
    pub batch_id: Option<BatchId>,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGoodsReceipt {
    pub order: PurchaseOrderId,
    pub location: LocationId,
    pub supplier_document: String,
    pub received_on: Date,
    pub notes: Option<String>,
    pub lines: Vec<NewReceiptLine>,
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
    /// post one ledger receipt into quarantine, add the quantities to the order lines, move
    /// the order's status, and mark the receipt posted.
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
}
