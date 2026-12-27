//! Packing, delivery runs, dispatch, proof of delivery and counter hand-over (plan
//! `sales-delivery`, phase 2; ADR 0016).
//!
//! Each command is one transaction: claim the idempotency key, lock (run, then orders in id
//! order, then each SKU's stock in SKU order), check the version, post, write, audit, store the
//! result. Stock leaves the ledger at delivery (G1): a run's dispatch moves packed stock from
//! staging into transit; a delivered stop issues it from transit; what comes back goes to
//! staging, or to quarantine or damaged.

use medina_domain::sales::customers::DocumentStyle;
use medina_domain::sales::delivery::{
    FailureReason, LineReport, PackOutcome, RunStatus, StopKind, StopStatus,
};
use medina_domain::sales::orders::{Fulfilment, OrderStatus};
use medina_domain::shared::ids::{
    BatchId, BranchId, CustomerId, DeliveryRunId, LocationId, OrganizationId, SalesOrderId, SkuId,
    TransferId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::CommandMeta;
use crate::error::AppResult;

/// Base units of one batch of an order line, by where they are, and the store location the
/// batch was picked from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageBatch {
    pub batch_id: BatchId,
    pub lot_number: String,
    pub expires_on: Date,
    pub location_id: LocationId,
    pub location_code: String,
    pub staged: i64,
    pub packed: i64,
    pub in_transit: i64,
    pub delivered: i64,
}

/// An order line as the warehouse sees it (sale units).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarehouseLine {
    pub line_no: i32,
    pub sku_id: SkuId,
    pub unit_code: String,
    pub per_unit: i64,
    pub quantity: i64,
    pub reserved: i64,
    pub backordered: i64,
    pub cancelled: i64,
    pub staged: i64,
    pub packed: i64,
    pub in_transit: i64,
    pub delivered: i64,
    pub batches: Vec<StageBatch>,
}

/// One packing check, or a sending back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackRecord {
    pub outcome: PackOutcome,
    /// (line, units counted).
    pub counts: Vec<(i32, i64)>,
    pub cartons: Option<i32>,
    pub note: Option<String>,
    pub override_reason: Option<String>,
    pub packed_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub packed_at: OffsetDateTime,
}

/// A confirmed order as the warehouse and the counter see it: what is where, and the packing
/// checks. The organization and site are named for the delivery note's header (left off a
/// plain note, BD-58).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarehouseOrder {
    pub id: SalesOrderId,
    pub number: i32,
    pub site_id: BranchId,
    pub site_code: String,
    pub site_name: String,
    pub organization_name: String,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub document_style: DocumentStyle,
    pub fulfilment: Fulfilment,
    pub status: OrderStatus,
    pub version: i32,
    pub delivery_label: Option<String>,
    pub delivery_address: Option<String>,
    pub delivery_town: Option<String>,
    pub route_id: Option<uuid::Uuid>,
    pub route_name: Option<String>,
    pub requested_delivery_on: Option<Date>,
    pub lines: Vec<WarehouseLine>,
    pub packs: Vec<PackRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackInput {
    pub expected_version: i32,
    /// (line, units counted): every line with staged units, exactly as picked.
    pub counts: Vec<(i32, i64)>,
    pub cartons: i32,
    pub note: Option<String>,
    /// A head of branch checking units they picked themselves (a one-person branch, G4).
    pub override_reason: Option<String>,
}

/// Counts by stage at one site, overall and per route (orders, not lines).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StageCounts {
    pub to_pick: i64,
    pub picking: i64,
    pub to_pack: i64,
    pub sent_back: i64,
    pub ready: i64,
    pub on_the_road: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardRoute {
    pub route_id: Option<uuid::Uuid>,
    pub route_name: Option<String>,
    pub counts: StageCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub site_id: BranchId,
    pub counts: StageCounts,
    pub delivered_today: i64,
    pub runs_on_the_road: i64,
    pub routes: Vec<BoardRoute>,
}

/// A packed order waiting for a run (or the counter), oldest check first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadyOrder {
    pub order_id: SalesOrderId,
    pub number: i32,
    pub customer_name: String,
    pub fulfilment: Fulfilment,
    pub delivery_town: Option<String>,
    pub route_id: Option<uuid::Uuid>,
    pub route_name: Option<String>,
    pub requested_delivery_on: Option<Date>,
    pub cartons: Option<i32>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub packed_at: Option<OffsetDateTime>,
    /// The planned or dispatched run it is on, if any.
    pub run_number: Option<i32>,
    /// The order's version, for a counter hand-over from this list.
    pub version: i32,
}

/// A confirmed order with held stock not yet on a pick list: what the warehouse picks next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToPickOrder {
    pub order_id: SalesOrderId,
    pub number: i32,
    pub customer_name: String,
    pub fulfilment: Fulfilment,
    pub delivery_town: Option<String>,
    pub route_id: Option<uuid::Uuid>,
    pub route_name: Option<String>,
    pub requested_delivery_on: Option<Date>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub confirmed_at: Option<OffsetDateTime>,
    /// Lines with held stock not on an open pick list.
    pub line_count: i64,
}

/// What a run's stop is, as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopRef {
    Order(SalesOrderId),
    Transfer(TransferId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunInput {
    pub site: BranchId,
    pub route_id: Option<uuid::Uuid>,
    pub run_date: Date,
    pub vehicle: Option<String>,
    pub driver: Option<String>,
    pub note: Option<String>,
    pub stops: Vec<StopRef>,
}

/// One order line's outcome at a stop (sale units).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopLine {
    pub line_no: i32,
    pub delivered: i64,
    pub returned: i64,
    pub refused: i64,
    pub damaged: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunStop {
    pub stop_no: i32,
    pub kind: StopKind,
    pub order_id: Option<SalesOrderId>,
    pub order_number: Option<i32>,
    pub transfer_id: Option<TransferId>,
    pub transfer_number: Option<i32>,
    /// The customer, or the receiving branch of a transfer.
    pub party: String,
    pub delivery_address: Option<String>,
    pub delivery_town: Option<String>,
    pub status: StopStatus,
    pub failure_reason: Option<FailureReason>,
    pub reason: Option<String>,
    pub received_by: Option<String>,
    pub delivered_on: Option<Date>,
    pub lines: Vec<StopLine>,
    pub recorded_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub recorded_at: Option<OffsetDateTime>,
    pub has_scan: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryRun {
    pub id: DeliveryRunId,
    pub number: i32,
    pub site_id: BranchId,
    pub route_id: Option<uuid::Uuid>,
    pub route_name: Option<String>,
    pub run_date: Date,
    pub vehicle: Option<String>,
    pub driver: Option<String>,
    pub note: Option<String>,
    pub status: RunStatus,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub dispatched_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub dispatched_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    pub version: i32,
    pub stops: Vec<RunStop>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSummary {
    pub id: DeliveryRunId,
    pub number: i32,
    pub site_id: BranchId,
    pub route_name: Option<String>,
    pub run_date: Date,
    pub vehicle: Option<String>,
    pub driver: Option<String>,
    pub status: RunStatus,
    pub stop_count: i64,
    pub pending_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunFilter {
    pub site: Option<BranchId>,
    /// Sites the caller may read; `None` for every site (filtered before the limit).
    pub sites: Option<Vec<BranchId>>,
    pub status: Option<RunStatus>,
    pub run_date: Option<Date>,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutcomeInput {
    pub expected_version: i32,
    pub status: StopStatus,
    pub failure_reason: Option<FailureReason>,
    pub reason: Option<String>,
    pub received_by: Option<String>,
    /// Defaults to the run's date.
    pub delivered_on: Option<Date>,
    pub lines: Vec<LineReport>,
    /// What the driver collected (plan `finance-revision` F4): a customer on cash terms pays
    /// before a stop is marked delivered.
    pub collected: Option<crate::ports::payment_on_delivery::Collected>,
}

pub trait DeliveryStore: Send + Sync {
    fn warehouse_order(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
    ) -> impl Future<Output = AppResult<Option<WarehouseOrder>>> + Send;

    /// Checks the staged units: staged → packed (G4: never by their picker unless overridden).
    fn pack(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        input: &PackInput,
    ) -> impl Future<Output = AppResult<WarehouseOrder>> + Send;

    /// The counts did not match: recorded with a reason, nothing moves.
    fn send_back(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<WarehouseOrder>> + Send;

    /// A collect order's reserved stock issued at the counter (G10).
    fn hand_over(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
    ) -> impl Future<Output = AppResult<WarehouseOrder>> + Send;

    fn board(
        &self,
        organization: OrganizationId,
        site: BranchId,
        requested_on: Option<Date>,
    ) -> impl Future<Output = AppResult<Board>> + Send;

    fn ready(
        &self,
        organization: OrganizationId,
        site: BranchId,
    ) -> impl Future<Output = AppResult<Vec<ReadyOrder>>> + Send;

    fn to_pick(
        &self,
        organization: OrganizationId,
        site: BranchId,
    ) -> impl Future<Output = AppResult<Vec<ToPickOrder>>> + Send;

    fn create_run(
        &self,
        meta: &CommandMeta,
        input: &RunInput,
    ) -> impl Future<Output = AppResult<DeliveryRun>> + Send;

    fn replace_run(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        expected_version: i32,
        input: &RunInput,
    ) -> impl Future<Output = AppResult<DeliveryRun>> + Send;

    fn run(
        &self,
        organization: OrganizationId,
        id: DeliveryRunId,
    ) -> impl Future<Output = AppResult<Option<DeliveryRun>>> + Send;

    fn runs(
        &self,
        organization: OrganizationId,
        filter: &RunFilter,
    ) -> impl Future<Output = AppResult<Vec<RunSummary>>> + Send;

    /// Cancels a planned run with a reason; its stops are released.
    fn cancel_run(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<DeliveryRun>> + Send;

    /// Moves every order stop's packed stock into transit, all or nothing.
    fn dispatch_run(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        expected_version: i32,
    ) -> impl Future<Output = AppResult<DeliveryRun>> + Send;

    fn record_outcome(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        stop_no: i32,
        input: &OutcomeInput,
    ) -> impl Future<Output = AppResult<DeliveryRun>> + Send;

    fn put_scan(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        stop_no: i32,
        content_type: &str,
        bytes: &[u8],
    ) -> impl Future<Output = AppResult<DeliveryRun>> + Send;

    fn scan(
        &self,
        organization: OrganizationId,
        id: DeliveryRunId,
        stop_no: i32,
    ) -> impl Future<Output = AppResult<Option<(String, Vec<u8>)>>> + Send;
}
