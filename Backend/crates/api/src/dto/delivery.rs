//! Warehouse and delivery run shapes (plan `sales-delivery`, phase 2; ADR 0016). Quantities on
//! lines are in sale units; on batches, in base units.

use medina_application::ports::delivery::{
    Board, BoardRoute, DeliveryRun, PackRecord, ReadyOrder, RunStop, RunSummary, StageBatch,
    StageCounts, StopLine, ToPickOrder, WarehouseLine, WarehouseOrder,
};
use medina_application::ports::names::Names;
use medina_domain::sales::delivery::{FailureReason, PackOutcome, RunStatus, StopKind, StopStatus};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::customers::DocumentStyleDto;
use super::sales_orders::{FulfilmentDto, OrderStatusDto};

macro_rules! mirror {
    ($(#[$meta:meta])* $dto:ident <=> $domain:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $dto { $($variant),+ }

        impl From<$domain> for $dto {
            fn from(v: $domain) -> Self {
                match v { $($domain::$variant => Self::$variant),+ }
            }
        }

        impl From<$dto> for $domain {
            fn from(v: $dto) -> Self {
                match v { $($dto::$variant => Self::$variant),+ }
            }
        }
    };
}

mirror!(
    /// `packed`: counted and checked; `sent_back`: the counts did not match, back to the picker.
    PackOutcomeDto <=> PackOutcome { Packed, SentBack }
);
mirror!(
    /// Planned (stops can change), dispatched (on the road), completed (every outcome in) or
    /// cancelled (while planned; its stops released).
    DeliveryRunStatusDto <=> RunStatus { Planned, Dispatched, Completed, Cancelled }
);
mirror!(
    /// A packed sales order, or a transfer already dispatched by its own command.
    StopKindDto <=> StopKind { Order, Transfer }
);
mirror!(
    /// A stop's outcome, recorded when the driver is back.
    StopStatusDto <=> StopStatus { Pending, Delivered, PartlyDelivered, Failed }
);
mirror!(
    /// Why nothing was delivered: `refused` goes to quarantine; the others back to staging.
    FailureReasonDto <=> FailureReason { Closed, Refused, WrongAddress, Other }
);

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct StageBatchDto {
    pub batch_id: Uuid,
    pub lot_number: String,
    /// `YYYY-MM-DD`.
    pub expires_on: String,
    /// Where it was picked from (and goes back to if cancelled).
    pub location_id: Uuid,
    pub location_code: String,
    pub staged: i64,
    pub packed: i64,
    pub in_transit: i64,
    pub delivered: i64,
}

impl From<&StageBatch> for StageBatchDto {
    fn from(b: &StageBatch) -> Self {
        Self {
            batch_id: b.batch_id.as_uuid(),
            lot_number: b.lot_number.clone(),
            expires_on: b.expires_on.to_string(),
            location_id: b.location_id.as_uuid(),
            location_code: b.location_code.clone(),
            staged: b.staged,
            packed: b.packed,
            in_transit: b.in_transit,
            delivered: b.delivered,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct WarehouseLineDto {
    pub line_no: i32,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub unit_code: String,
    pub per_unit: i64,
    pub quantity: i64,
    pub reserved: i64,
    pub backordered: i64,
    pub cancelled: i64,
    /// Picked, waiting for the packing check.
    pub staged: i64,
    /// Checked and packed, ready for a run.
    pub packed: i64,
    pub in_transit: i64,
    pub delivered: i64,
    pub batches: Vec<StageBatchDto>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PackCountDto {
    pub line_no: i32,
    pub quantity: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PackRecordDto {
    pub outcome: PackOutcomeDto,
    pub counts: Vec<PackCountDto>,
    pub cartons: Option<i32>,
    /// The packer's note; for `sent_back`, why.
    pub note: Option<String>,
    /// A head of branch packing what they picked themselves (one-person branch).
    pub override_reason: Option<String>,
    pub packed_by: Uuid,
    pub packed_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub packed_at: OffsetDateTime,
}

impl PackRecordDto {
    fn named(p: &PackRecord, names: &Names) -> Self {
        Self {
            outcome: p.outcome.into(),
            counts: p
                .counts
                .iter()
                .map(|(line_no, quantity)| PackCountDto {
                    line_no: *line_no,
                    quantity: *quantity,
                })
                .collect(),
            cartons: p.cartons,
            note: p.note.clone(),
            override_reason: p.override_reason.clone(),
            packed_by: p.packed_by.as_uuid(),
            packed_by_name: names.user(p.packed_by),
            packed_at: p.packed_at,
        }
    }
}

/// A sales order as the warehouse sees it: each line's stage and the batches behind it. As a
/// delivery note, a `plain` customer's note leaves out the organization and site names.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct WarehouseOrderDto {
    pub id: Uuid,
    pub number: i32,
    pub site_id: Uuid,
    pub site_code: String,
    pub site_name: String,
    pub organization_name: String,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub document_style: DocumentStyleDto,
    pub fulfilment: FulfilmentDto,
    pub status: OrderStatusDto,
    pub version: i32,
    pub delivery_label: Option<String>,
    pub delivery_address: Option<String>,
    pub delivery_town: Option<String>,
    pub route_id: Option<Uuid>,
    pub route_name: Option<String>,
    pub requested_delivery_on: Option<String>,
    pub lines: Vec<WarehouseLineDto>,
    pub packs: Vec<PackRecordDto>,
}

impl WarehouseOrderDto {
    pub fn named(o: &WarehouseOrder, names: &Names) -> Self {
        Self {
            id: o.id.as_uuid(),
            number: o.number,
            site_id: o.site_id.as_uuid(),
            site_code: o.site_code.clone(),
            site_name: o.site_name.clone(),
            organization_name: o.organization_name.clone(),
            customer_id: o.customer_id.as_uuid(),
            customer_code: o.customer_code.clone(),
            customer_name: o.customer_name.clone(),
            document_style: o.document_style.into(),
            fulfilment: o.fulfilment.into(),
            status: o.status.into(),
            version: o.version,
            delivery_label: o.delivery_label.clone(),
            delivery_address: o.delivery_address.clone(),
            delivery_town: o.delivery_town.clone(),
            route_id: o.route_id,
            route_name: o.route_name.clone(),
            requested_delivery_on: o.requested_delivery_on.map(|d| d.to_string()),
            lines: o
                .lines
                .iter()
                .map(|l: &WarehouseLine| {
                    let (stock_code, sku_label) = names.sku(l.sku_id);
                    WarehouseLineDto {
                        line_no: l.line_no,
                        sku_id: l.sku_id.as_uuid(),
                        stock_code,
                        sku_label,
                        unit_code: l.unit_code.clone(),
                        per_unit: l.per_unit,
                        quantity: l.quantity,
                        reserved: l.reserved,
                        backordered: l.backordered,
                        cancelled: l.cancelled,
                        staged: l.staged,
                        packed: l.packed,
                        in_transit: l.in_transit,
                        delivered: l.delivered,
                        batches: l.batches.iter().map(StageBatchDto::from).collect(),
                    }
                })
                .collect(),
            packs: o
                .packs
                .iter()
                .map(|p| PackRecordDto::named(p, names))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PackLineRequest {
    pub line_no: i32,
    /// Units counted, in the line's sale unit: must equal what was picked.
    pub quantity: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PackRequest {
    pub expected_version: i32,
    /// Every line with picked stock waiting, counted.
    pub lines: Vec<PackLineRequest>,
    /// 1-1000.
    pub cartons: i32,
    pub note: Option<String>,
    /// Only a head of branch packing what they picked (a one-person branch); needs a reason.
    pub override_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SendBackRequest {
    pub expected_version: i32,
    /// What did not match.
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HandOverRequest {
    pub expected_version: i32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct StageCountsDto {
    /// Orders with reserved stock not yet on a pick list.
    pub to_pick: i64,
    /// Orders on an open pick list.
    pub picking: i64,
    /// Orders with picked stock waiting for the packing check.
    pub to_pack: i64,
    /// Of those, the ones whose last check sent them back.
    pub sent_back: i64,
    /// Orders with packed stock waiting for a run.
    pub ready: i64,
    pub on_the_road: i64,
}

impl From<&StageCounts> for StageCountsDto {
    fn from(c: &StageCounts) -> Self {
        Self {
            to_pick: c.to_pick,
            picking: c.picking,
            to_pack: c.to_pack,
            sent_back: c.sent_back,
            ready: c.ready,
            on_the_road: c.on_the_road,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BoardRouteDto {
    /// `null`: orders without a route (and collect orders).
    pub route_id: Option<Uuid>,
    pub route_name: Option<String>,
    pub counts: StageCountsDto,
}

/// Order counts by stage for one site, in total and by route.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BoardDto {
    pub site_id: Uuid,
    pub counts: StageCountsDto,
    /// Orders with a delivery dated today (the site's day).
    pub delivered_today: i64,
    pub runs_on_the_road: i64,
    pub routes: Vec<BoardRouteDto>,
}

impl From<&Board> for BoardDto {
    fn from(b: &Board) -> Self {
        Self {
            site_id: b.site_id.as_uuid(),
            counts: (&b.counts).into(),
            delivered_today: b.delivered_today,
            runs_on_the_road: b.runs_on_the_road,
            routes: b
                .routes
                .iter()
                .map(|r: &BoardRoute| BoardRouteDto {
                    route_id: r.route_id,
                    route_name: r.route_name.clone(),
                    counts: (&r.counts).into(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BoardQuery {
    pub site_id: Uuid,
    /// `YYYY-MM-DD`: only orders requested for that day.
    pub date: Option<String>,
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SiteQuery {
    pub site_id: Uuid,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ReadyOrderDto {
    pub order_id: Uuid,
    pub number: i32,
    pub customer_name: String,
    pub fulfilment: FulfilmentDto,
    pub delivery_town: Option<String>,
    pub route_id: Option<Uuid>,
    pub route_name: Option<String>,
    pub requested_delivery_on: Option<String>,
    pub cartons: Option<i32>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub packed_at: Option<OffsetDateTime>,
    /// The planned run it is on, if any (DR number).
    pub run_number: Option<i32>,
    /// The order's version, for a counter hand-over from this list.
    pub version: i32,
}

impl From<&ReadyOrder> for ReadyOrderDto {
    fn from(r: &ReadyOrder) -> Self {
        Self {
            order_id: r.order_id.as_uuid(),
            number: r.number,
            customer_name: r.customer_name.clone(),
            fulfilment: r.fulfilment.into(),
            delivery_town: r.delivery_town.clone(),
            route_id: r.route_id,
            route_name: r.route_name.clone(),
            requested_delivery_on: r.requested_delivery_on.map(|d| d.to_string()),
            cartons: r.cartons,
            packed_at: r.packed_at,
            run_number: r.run_number,
            version: r.version,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ReadyList {
    pub items: Vec<ReadyOrderDto>,
}

/// One stop: exactly one of `order_id` and `transfer_id`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StopRequest {
    pub order_id: Option<Uuid>,
    pub transfer_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RunRequest {
    pub site_id: Uuid,
    pub route_id: Option<Uuid>,
    /// `YYYY-MM-DD`.
    pub run_date: String,
    pub vehicle: Option<String>,
    pub driver: Option<String>,
    pub note: Option<String>,
    /// In delivery order, 1-200.
    pub stops: Vec<StopRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReplaceRunRequest {
    pub expected_version: i32,
    #[serde(flatten)]
    pub run: RunRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DispatchRunRequest {
    pub expected_version: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CancelRunRequest {
    pub expected_version: i32,
    /// Why the run is not going out (1 to 500 characters).
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StopLineDto {
    pub line_no: i32,
    pub delivered: i64,
    /// Back to staging, ready to send again.
    pub returned: i64,
    /// Refused by the customer: to quarantine, out of the order.
    pub refused: i64,
    /// Damaged: to quarantine, out of the order.
    pub damaged: i64,
}

impl From<&StopLine> for StopLineDto {
    fn from(l: &StopLine) -> Self {
        Self {
            line_no: l.line_no,
            delivered: l.delivered,
            returned: l.returned,
            refused: l.refused,
            damaged: l.damaged,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RunStopDto {
    pub stop_no: i32,
    pub kind: StopKindDto,
    pub order_id: Option<Uuid>,
    pub order_number: Option<i32>,
    pub transfer_id: Option<Uuid>,
    pub transfer_number: Option<i32>,
    /// The customer, or the receiving branch.
    pub party: String,
    pub delivery_address: Option<String>,
    pub delivery_town: Option<String>,
    pub status: StopStatusDto,
    pub failure_reason: Option<FailureReasonDto>,
    pub reason: Option<String>,
    pub received_by: Option<String>,
    pub delivered_on: Option<String>,
    pub lines: Vec<StopLineDto>,
    pub recorded_by: Option<Uuid>,
    pub recorded_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub recorded_at: Option<OffsetDateTime>,
    /// A signed delivery note or photo is kept.
    pub has_scan: bool,
}

impl RunStopDto {
    fn named(s: &RunStop, names: &Names) -> Self {
        Self {
            stop_no: s.stop_no,
            kind: s.kind.into(),
            order_id: s.order_id.map(|o| o.as_uuid()),
            order_number: s.order_number,
            transfer_id: s.transfer_id.map(|t| t.as_uuid()),
            transfer_number: s.transfer_number,
            party: s.party.clone(),
            delivery_address: s.delivery_address.clone(),
            delivery_town: s.delivery_town.clone(),
            status: s.status.into(),
            failure_reason: s.failure_reason.map(Into::into),
            reason: s.reason.clone(),
            received_by: s.received_by.clone(),
            delivered_on: s.delivered_on.map(|d| d.to_string()),
            lines: s.lines.iter().map(StopLineDto::from).collect(),
            recorded_by: s.recorded_by.map(|u| u.as_uuid()),
            recorded_by_name: names.user_opt(s.recorded_by),
            recorded_at: s.recorded_at,
            has_scan: s.has_scan,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DeliveryRunDto {
    pub id: Uuid,
    pub number: i32,
    pub site_id: Uuid,
    pub route_id: Option<Uuid>,
    pub route_name: Option<String>,
    pub run_date: String,
    pub vehicle: Option<String>,
    pub driver: Option<String>,
    pub note: Option<String>,
    pub status: DeliveryRunStatusDto,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub dispatched_by: Option<Uuid>,
    pub dispatched_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub dispatched_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    pub version: i32,
    pub stops: Vec<RunStopDto>,
}

impl DeliveryRunDto {
    pub fn named(r: &DeliveryRun, names: &Names) -> Self {
        Self {
            id: r.id.as_uuid(),
            number: r.number,
            site_id: r.site_id.as_uuid(),
            route_id: r.route_id,
            route_name: r.route_name.clone(),
            run_date: r.run_date.to_string(),
            vehicle: r.vehicle.clone(),
            driver: r.driver.clone(),
            note: r.note.clone(),
            status: r.status.into(),
            created_by: r.created_by.as_uuid(),
            created_by_name: names.user(r.created_by),
            created_at: r.created_at,
            dispatched_by: r.dispatched_by.map(|u| u.as_uuid()),
            dispatched_by_name: names.user_opt(r.dispatched_by),
            dispatched_at: r.dispatched_at,
            completed_at: r.completed_at,
            version: r.version,
            stops: r
                .stops
                .iter()
                .map(|s| RunStopDto::named(s, names))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DeliveryRunSummaryDto {
    pub id: Uuid,
    pub number: i32,
    pub site_id: Uuid,
    pub route_name: Option<String>,
    pub run_date: String,
    pub vehicle: Option<String>,
    pub driver: Option<String>,
    pub status: DeliveryRunStatusDto,
    pub stop_count: i64,
    /// Stops without an outcome yet.
    pub pending_count: i64,
}

impl From<&RunSummary> for DeliveryRunSummaryDto {
    fn from(r: &RunSummary) -> Self {
        Self {
            id: r.id.as_uuid(),
            number: r.number,
            site_id: r.site_id.as_uuid(),
            route_name: r.route_name.clone(),
            run_date: r.run_date.to_string(),
            vehicle: r.vehicle.clone(),
            driver: r.driver.clone(),
            status: r.status.into(),
            stop_count: r.stop_count,
            pending_count: r.pending_count,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DeliveryRunPage {
    pub items: Vec<DeliveryRunSummaryDto>,
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RunQuery {
    pub site_id: Option<Uuid>,
    pub status: Option<DeliveryRunStatusDto>,
    /// `YYYY-MM-DD`.
    pub run_date: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct LineReportRequest {
    pub line_no: i32,
    pub delivered: i64,
    #[serde(default)]
    pub refused: i64,
    #[serde(default)]
    pub damaged: i64,
}

/// What happened at a stop. `delivered`: everything on the road for it was received;
/// `partly_delivered`: `lines` say what was delivered, refused or damaged, the rest comes back;
/// `failed`: nothing delivered, with `failure_reason`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OutcomeRequest {
    pub expected_version: i32,
    pub status: StopStatusDto,
    pub failure_reason: Option<FailureReasonDto>,
    /// Needed for `partly_delivered` and for the failure reason `other`.
    pub reason: Option<String>,
    /// Who signed for it (delivered or partly delivered).
    pub received_by: Option<String>,
    /// `YYYY-MM-DD`; default the run's date.
    pub delivered_on: Option<String>,
    #[serde(default)]
    pub lines: Vec<LineReportRequest>,
    /// What the driver collected. A customer on cash terms pays before a stop is marked
    /// delivered: the driver's collection, a payment already confirmed, or the head of
    /// branch's delivery on credit. Less than was due shows as a shortage on the run.
    pub collected: Option<CollectedRequest>,
}

/// Money the driver collected at a stop.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CollectedRequest {
    /// `cash` or `mpesa`.
    #[schema(example = "cash")]
    pub method: String,
    #[schema(example = "2320.00")]
    pub amount: String,
    /// The M-Pesa code the customer showed, for `mpesa`.
    pub code: Option<String>,
}

/// A confirmed order with held stock not yet on a pick list.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ToPickOrderDto {
    pub order_id: Uuid,
    pub number: i32,
    pub customer_name: String,
    pub fulfilment: FulfilmentDto,
    pub delivery_town: Option<String>,
    pub route_id: Option<Uuid>,
    pub route_name: Option<String>,
    pub requested_delivery_on: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub confirmed_at: Option<OffsetDateTime>,
    /// Lines with held stock not on an open pick list.
    pub line_count: i64,
}

impl From<&ToPickOrder> for ToPickOrderDto {
    fn from(r: &ToPickOrder) -> Self {
        Self {
            order_id: r.order_id.as_uuid(),
            number: r.number,
            customer_name: r.customer_name.clone(),
            fulfilment: r.fulfilment.into(),
            delivery_town: r.delivery_town.clone(),
            route_id: r.route_id,
            route_name: r.route_name.clone(),
            requested_delivery_on: r.requested_delivery_on.map(|d| d.to_string()),
            confirmed_at: r.confirmed_at,
            line_count: r.line_count,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ToPickList {
    /// Requested delivery date first, then the oldest confirmation.
    pub items: Vec<ToPickOrderDto>,
}
