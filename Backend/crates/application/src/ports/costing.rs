//! SKU cost reads (BD-07). The cost itself moves inside goods receipt postings and their
//! reversals, in the receiving and ledger stores.

use medina_domain::costing::CostChangeKind;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    CostChangeId, GoodsReceiptId, OrganizationId, PostingId, SkuId, UserId,
};
use time::{Date, OffsetDateTime};

use crate::error::AppResult;

/// A SKU's weighted-average cost in the organization's one cost pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkuCost {
    pub sku_id: SkuId,
    /// Per base unit, 6 places; `None` until a costed receipt posts.
    pub average_cost: Option<Decimal>,
    /// The latest receipt still standing, per base unit: a reference, not the valuation.
    pub last_receipt_cost: Option<Decimal>,
    pub last_goods_receipt_id: Option<GoodsReceiptId>,
    pub last_goods_receipt_number: Option<i64>,
    pub last_received_on: Option<Date>,
    /// Every bucket at every site, base units.
    pub on_hand: i64,
    pub updated_at: Option<OffsetDateTime>,
    /// How many times the average moved.
    pub version: i32,
}

/// One move of a SKU's average.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostChange {
    pub id: CostChangeId,
    pub kind: CostChangeKind,
    pub goods_receipt_id: GoodsReceiptId,
    pub goods_receipt_number: i64,
    pub posting_id: PostingId,
    pub on_hand_before: i64,
    /// Base units in (receipt) or out (reversal, negative).
    pub quantity: i64,
    /// Landed value in or out, signed like `quantity`.
    pub value: Decimal,
    pub unit_cost: Decimal,
    pub average_before: Option<Decimal>,
    pub average_after: Decimal,
    pub changed_by: UserId,
    pub changed_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostChangePage {
    pub items: Vec<CostChange>,
    pub next_before: Option<CostChangeId>,
}

pub trait CostStore: Send + Sync {
    /// `None` when the organization has no such SKU.
    fn sku_cost(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> impl Future<Output = AppResult<Option<SkuCost>>> + Send;

    /// Newest first.
    fn cost_changes(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        before: Option<CostChangeId>,
        limit: u32,
    ) -> impl Future<Output = AppResult<CostChangePage>> + Send;
}
