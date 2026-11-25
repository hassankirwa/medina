//! Stock ledger store (increment 3, ADR 0012).
//!
//! Every stock change goes through [`InventoryStore::post`] or [`InventoryStore::reverse`],
//! each one database transaction. The store locks, converts and checks with the rules in
//! `crate::inventory`, and the database re-checks them (migration `stock_ledger`).

use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{Expiry, ExpiryPrecision, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, OrganizationId, PostingId, SkuId, SkuUomId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// Which batch a line is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchRef {
    /// A batch already recorded.
    Id(BatchId),
    /// A lot as printed: the SKU's batch with that lot number, recorded on first receipt. Only
    /// a line that adds stock may name a lot that is not recorded yet.
    Lot {
        lot_number: LotNumber,
        expiry: Expiry,
        manufactured_on: Option<Date>,
    },
}

/// One line to post: `quantity` of `unit` (signed: positive adds, negative takes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostingLine {
    pub location_id: LocationId,
    pub sku_id: SkuId,
    pub batch: BatchRef,
    pub bucket: StockBucket,
    pub quantity: i64,
    pub unit: UnitCode,
}

/// The document a posting comes from. One document posts once per organization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostingSource {
    /// `goods_receipt`, `stock_adjustment`… (lower case, digits and `_`).
    pub kind: String,
    pub id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPosting {
    /// The site (branch) owning every location of the lines.
    pub site: BranchId,
    /// Not `Reversal`: reversals are made with [`InventoryStore::reverse`].
    pub kind: PostingKind,
    pub source: PostingSource,
    pub reason: Option<String>,
    pub lines: Vec<PostingLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub id: BatchId,
    pub sku_id: SkuId,
    pub lot_number: String,
    pub expires_on: Date,
    pub expiry_precision: ExpiryPrecision,
    pub manufactured_on: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostedLine {
    pub line_no: i16,
    pub location_id: LocationId,
    pub sku_id: SkuId,
    pub batch: Batch,
    pub bucket: StockBucket,
    /// Signed base units.
    pub quantity: i64,
    pub entered_quantity: i64,
    pub entered_unit: String,
    /// The unit version used; `None` for the base unit.
    pub sku_uom_id: Option<SkuUomId>,
    pub factor_numerator: i32,
    pub factor_denominator: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Posting {
    pub id: PostingId,
    pub site: BranchId,
    /// The site's number for this posting: 1, 2, 3… without gaps.
    pub site_seq: i64,
    pub kind: PostingKind,
    pub source: PostingSource,
    pub reason: Option<String>,
    pub reverses: Option<PostingId>,
    pub posted_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub posted_at: OffsetDateTime,
    pub lines: Vec<PostedLine>,
}

pub trait InventoryStore: Send + Sync {
    /// Posts `posting` in one transaction. The same source document again returns the
    /// posting already made when its lines are the same, and is refused otherwise.
    fn post(
        &self,
        meta: &CommandMeta,
        posting: &NewPosting,
    ) -> impl Future<Output = AppResult<Posting>> + Send;

    /// Posts the exact negation of `posting`, once, with `reason`.
    fn reverse(
        &self,
        meta: &CommandMeta,
        posting: PostingId,
        reason: &str,
    ) -> impl Future<Output = AppResult<Posting>> + Send;

    fn get_posting(
        &self,
        organization: OrganizationId,
        posting: PostingId,
    ) -> impl Future<Output = AppResult<Option<Posting>>> + Send;
}
