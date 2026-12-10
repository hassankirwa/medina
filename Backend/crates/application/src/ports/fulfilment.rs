//! Fulfilment store (plan `sales-delivery`, phase 1): pick lists.
//!
//! Each command is one transaction: claim the idempotency key, lock the pick list, check its
//! version, write, audit, store the result. Recording a pick consumes the order line's
//! reservations and posts `sales_pick` (shelf → dispatch staging) in the same transaction,
//! under the per-SKU stock lock (ADR 0015, ADR 0016).

use medina_domain::sales::fulfilment::{PickLineStatus, PickListStatus, ShortReason};
use medina_domain::sales::orders::ShortAction;
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, OrganizationId, PickLineId, PickListId, PostingId, SalesOrderId,
    SkuId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::CommandMeta;
use crate::error::AppResult;

/// Stock of one batch at one location, in base units: held for the line, or picked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickBatch {
    pub location_id: LocationId,
    pub location_code: String,
    pub batch_id: BatchId,
    pub lot_number: String,
    pub expires_on: Date,
    pub base_quantity: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickLine {
    pub id: PickLineId,
    pub line_no: i32,
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub customer_name: Option<String>,
    pub order_line_no: i32,
    pub sku_id: SkuId,
    pub unit_code: String,
    pub per_unit: i64,
    pub if_short: ShortAction,
    /// Units to pick (the order line's reserved units when the list was made).
    pub quantity: i64,
    pub status: PickLineStatus,
    pub picked_quantity: i64,
    pub short_quantity: i64,
    pub short_reason: Option<ShortReason>,
    pub short_note: Option<String>,
    pub swap_reason: Option<String>,
    pub posting_id: Option<PostingId>,
    pub picked_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub picked_at: Option<OffsetDateTime>,
    /// Where to pick from: the line's active reservations, earliest expiry first (pending only).
    #[serde(default)]
    pub suggested: Vec<PickBatch>,
    /// What was picked, from the posting.
    #[serde(default)]
    pub picked: Vec<PickBatch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickList {
    pub id: PickListId,
    pub number: i32,
    pub site_id: BranchId,
    pub status: PickListStatus,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    pub version: i32,
    /// By line number (location order of the first suggestion when made).
    pub lines: Vec<PickLine>,
}

/// One list in a listing (no lines).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickListSummary {
    pub id: PickListId,
    pub number: i32,
    pub site_id: BranchId,
    pub status: PickListStatus,
    pub created_by: UserId,
    pub created_at: OffsetDateTime,
    pub order_count: i64,
    pub line_count: i64,
    pub pending_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPickList {
    pub site: BranchId,
    pub orders: Vec<SalesOrderId>,
}

/// Units of one batch taken from one location (the line's sale unit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickTake {
    pub location_id: LocationId,
    pub batch_id: BatchId,
    pub quantity: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickInput {
    pub expected_version: i32,
    /// Empty when nothing was found (all short).
    pub takes: Vec<PickTake>,
    pub short_reason: Option<ShortReason>,
    pub short_note: Option<String>,
    /// Needed when a batch the line did not hold expires later than the earliest it held.
    pub swap_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PickListFilter {
    pub status: Option<PickListStatus>,
    pub site: Option<BranchId>,
    /// Sites the caller may read; `None` for every site.
    pub sites: Option<Vec<BranchId>>,
    pub limit: i64,
}

pub trait FulfilmentStore: Send + Sync {
    /// Makes a pick list of the confirmed (or partly picked) orders' reserved lines at `site`;
    /// the orders become `picking`.
    fn create_pick_list(
        &self,
        meta: &CommandMeta,
        list: &NewPickList,
    ) -> impl Future<Output = AppResult<PickList>> + Send;

    fn pick_list(
        &self,
        organization: OrganizationId,
        id: PickListId,
    ) -> impl Future<Output = AppResult<Option<PickList>>> + Send;

    fn pick_lists(
        &self,
        organization: OrganizationId,
        filter: &PickListFilter,
    ) -> impl Future<Output = AppResult<Vec<PickListSummary>>> + Send;

    /// Records one line's pick: consumes, releases, posts `sales_pick`, settles the order line.
    fn record_pick(
        &self,
        meta: &CommandMeta,
        id: PickListId,
        line_no: i32,
        input: &PickInput,
    ) -> impl Future<Output = AppResult<PickList>> + Send;
}
