//! Stock ledger store (increment 3, ADR 0012).
//!
//! Every stock change goes through [`InventoryStore::post`] or [`InventoryStore::reverse`],
//! each one database transaction. The store locks, converts and checks with the rules in
//! `crate::inventory`, and the database re-checks them (migration `stock_ledger`).

use medina_domain::catalogue::naming::StockCode;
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

/// The business document a posting belongs to when its source is one part of it: a stock
/// count posts its variances in parts of at most 500 lines (ADR 0018).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostingDocument {
    /// `stock_count`.
    pub kind: String,
    pub id: Uuid,
    /// SC-MAIN-000001.
    pub reference: String,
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
    /// The posting that reversed this one, if any (as of reading).
    #[serde(default)]
    pub reversed_by: Option<PostingId>,
    pub posted_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub posted_at: OffsetDateTime,
    pub lines: Vec<PostedLine>,
    /// The document it belongs to, when the source is a part of one (stock counts).
    #[serde(default)]
    pub document: Option<PostingDocument>,
}

/// A posting without its lines, for the ledger list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostingSummary {
    pub id: PostingId,
    pub site: BranchId,
    pub site_seq: i64,
    pub kind: PostingKind,
    pub source: PostingSource,
    pub reason: Option<String>,
    pub reverses: Option<PostingId>,
    pub reversed_by: Option<PostingId>,
    pub posted_by: UserId,
    /// The poster's display name.
    pub posted_by_name: String,
    pub posted_at: OffsetDateTime,
    pub line_count: i64,
    /// Distinct SKUs the posting moved.
    pub sku_count: i64,
    /// The first of them by stock code, at most [`POSTING_SKUS_SHOWN`].
    pub skus: Vec<PostingSku>,
    /// The document it belongs to, when the source is a part of one (stock counts).
    pub document: Option<PostingDocument>,
}

/// How many SKUs a posting summary names.
pub const POSTING_SKUS_SHOWN: i64 = 3;

/// A SKU a posting moved, as the ledger list names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostingSku {
    pub id: SkuId,
    pub stock_code: StockCode,
    pub label: String,
}

/// Which postings of a site to list. Dates are the site's local dates, both inclusive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PostingFilter {
    pub kind: Option<PostingKind>,
    /// Postings with an entry for this SKU.
    pub sku: Option<SkuId>,
    pub from: Option<Date>,
    pub to: Option<Date>,
    /// Exactly this source document kind (`goods_receipt`, `stock_adjustment`…).
    pub source_type: Option<String>,
}

/// Which balances of a site to read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BalanceFilter {
    pub sku: Option<SkuId>,
    pub location: Option<LocationId>,
    pub bucket: Option<StockBucket>,
    /// Also rows whose quantity is zero (stock that was there and is gone).
    pub include_empty: bool,
}

/// The key balances are ordered by; a page continues after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BalanceKey {
    pub sku: SkuId,
    pub location: LocationId,
    pub batch: BatchId,
    pub bucket: StockBucket,
}

/// Quantity on hand at one location, of one batch, in one bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockBalance {
    pub location_id: LocationId,
    pub location_code: String,
    pub sku_id: SkuId,
    pub batch: Batch,
    pub bucket: StockBucket,
    /// Base units.
    pub quantity: i64,
    /// The batch has expired at the site's local date: not usable, whatever its bucket.
    pub expired: bool,
    /// Held by active reservations (available bucket of an unexpired batch only; else 0).
    pub reserved: i64,
    pub last_posting_id: PostingId,
    pub updated_at: OffsetDateTime,
}

impl StockBalance {
    pub fn key(&self) -> BalanceKey {
        BalanceKey {
            sku: self.sku_id,
            location: self.location_id,
            batch: self.batch.id,
            bucket: self.bucket,
        }
    }
}

/// One SKU's stock at a site, in base units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SkuStock {
    /// Can be sold now: `available` stock of batches not expired at the site's local date.
    pub available: i64,
    /// Everything on hand at the site, in any bucket, expired or not.
    pub on_hand: i64,
    /// Of `available`, held by active reservations for orders (ADR 0015).
    pub reserved: i64,
}

impl SkuStock {
    /// What can still be promised: `available` less `reserved`.
    pub fn available_to_promise(&self) -> i64 {
        (self.available - self.reserved).max(0)
    }
}

/// A balance that differs from the sum of its ledger entries. None exist when all is well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerDifference {
    pub location_id: LocationId,
    pub sku_id: SkuId,
    pub batch_id: BatchId,
    pub bucket: StockBucket,
    pub ledger_quantity: i128,
    pub balance_quantity: i64,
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

    /// A site's balances ordered by SKU, location, batch and bucket, after `after`; at most
    /// `limit` rows.
    fn list_balances(
        &self,
        organization: OrganizationId,
        site: BranchId,
        filter: &BalanceFilter,
        after: Option<BalanceKey>,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<StockBalance>>> + Send;

    /// A site's postings matching `filter`, newest first, numbered below `before` (a site
    /// sequence number).
    fn list_postings(
        &self,
        organization: OrganizationId,
        site: BranchId,
        filter: &PostingFilter,
        before: Option<i64>,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<PostingSummary>>> + Send;

    /// Stock of each of `skus` at the site; a SKU with no stock there is left out.
    fn sku_stock(
        &self,
        organization: OrganizationId,
        site: BranchId,
        skus: &[SkuId],
    ) -> impl Future<Output = AppResult<Vec<(SkuId, SkuStock)>>> + Send;

    /// Balances at the site's locations that differ from their ledger.
    fn ledger_differences(
        &self,
        organization: OrganizationId,
        site: BranchId,
    ) -> impl Future<Output = AppResult<Vec<LedgerDifference>>> + Send;
}
