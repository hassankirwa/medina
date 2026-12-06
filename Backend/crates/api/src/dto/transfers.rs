//! Stock transfer shapes (ADR 0014; plan `branch-pricing` phase 3).

use medina_application::ports::inventory::StockBalance;
use medina_application::ports::names::Names;
use medina_application::ports::store::Branch;
use medina_application::ports::transfers::{
    DispatchInput, NewTransferLine, PickInput, ReceiveInput, ReceivedPick, ResolveInput,
    TransferLine, TransferPick, TransferResolution, TransferSummary,
};
use medina_application::transfers::TransferView;
use medina_domain::inventory::ExpiryPrecision;
use medina_domain::inventory::transfers::{ResolutionKind, TransferStatus, TransferStep};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BatchId, LocationId, SkuId};
use serde::{Deserialize, Deserializer, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::LocationDto;

/// `null` clears the field; leaving it out keeps it.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// `TR-00042`.
pub fn reference(number: i32) -> String {
    format!("TR-{number:05}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatusDto {
    Draft,
    Submitted,
    Approved,
    Rejected,
    Cancelled,
    Dispatched,
    Received,
}

impl From<TransferStatus> for TransferStatusDto {
    fn from(s: TransferStatus) -> Self {
        match s {
            TransferStatus::Draft => Self::Draft,
            TransferStatus::Submitted => Self::Submitted,
            TransferStatus::Approved => Self::Approved,
            TransferStatus::Rejected => Self::Rejected,
            TransferStatus::Cancelled => Self::Cancelled,
            TransferStatus::Dispatched => Self::Dispatched,
            TransferStatus::Received => Self::Received,
        }
    }
}

impl From<TransferStatusDto> for TransferStatus {
    fn from(s: TransferStatusDto) -> Self {
        match s {
            TransferStatusDto::Draft => Self::Draft,
            TransferStatusDto::Submitted => Self::Submitted,
            TransferStatusDto::Approved => Self::Approved,
            TransferStatusDto::Rejected => Self::Rejected,
            TransferStatusDto::Cancelled => Self::Cancelled,
            TransferStatusDto::Dispatched => Self::Dispatched,
            TransferStatusDto::Received => Self::Received,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransferStepDto {
    Submit,
    Approve,
    Reject,
    Cancel,
}

impl From<TransferStepDto> for TransferStep {
    fn from(s: TransferStepDto) -> Self {
        match s {
            TransferStepDto::Submit => Self::Submit,
            TransferStepDto::Approve => Self::Approve,
            TransferStepDto::Reject => Self::Reject,
            TransferStepDto::Cancel => Self::Cancel,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResolutionKindDto {
    /// It turned up: received now, available, at the transfer's receiving location.
    Found,
    /// Gone: written off from transit at the supplying site.
    Lost,
}

impl From<ResolutionKindDto> for ResolutionKind {
    fn from(k: ResolutionKindDto) -> Self {
        match k {
            ResolutionKindDto::Found => Self::Found,
            ResolutionKindDto::Lost => Self::Lost,
        }
    }
}

impl From<ResolutionKind> for ResolutionKindDto {
    fn from(k: ResolutionKind) -> Self {
        match k {
            ResolutionKind::Found => Self::Found,
            ResolutionKind::Lost => Self::Lost,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TransferLineRequest {
    pub sku_id: Uuid,
    /// One of the SKU's approved units, or its base unit.
    #[schema(example = "BOX")]
    pub unit_code: String,
    /// 1-1,000,000 of the unit.
    #[schema(example = 40)]
    pub quantity: i64,
}

impl From<&TransferLineRequest> for NewTransferLine {
    fn from(l: &TransferLineRequest) -> Self {
        Self {
            sku: SkuId::from_uuid(l.sku_id),
            unit_code: l.unit_code.clone(),
            quantity: l.quantity,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TransferRequest {
    /// The supplying site: the main warehouse.
    pub from_branch_id: Uuid,
    /// The receiving branch.
    pub to_branch_id: Uuid,
    pub note: Option<String>,
    /// 1-200 lines, one per SKU and unit.
    pub lines: Vec<TransferLineRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TransferPatch {
    pub expected_version: i32,
    /// `null` clears the note; leave it out to keep it.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<String>, nullable)]
    pub note: Option<Option<String>>,
    /// Replaces every line when given.
    pub lines: Option<Vec<TransferLineRequest>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TransferStepRequest {
    pub step: TransferStepDto,
    pub expected_version: i32,
    /// Required to reject or cancel: why.
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PickRequest {
    pub line_no: i32,
    pub batch_id: Uuid,
    /// A store location of the supplying site.
    pub location_id: Uuid,
    /// In the line's unit.
    pub quantity: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DispatchRequest {
    pub expected_version: i32,
    /// The batches picked; a line's picks total at most its quantity. A line left out is
    /// not sent.
    pub picks: Vec<PickRequest>,
}

impl From<&DispatchRequest> for DispatchInput {
    fn from(r: &DispatchRequest) -> Self {
        Self {
            expected_version: r.expected_version,
            picks: r
                .picks
                .iter()
                .map(|p| PickInput {
                    line_no: p.line_no,
                    batch: BatchId::from_uuid(p.batch_id),
                    location: LocationId::from_uuid(p.location_id),
                    quantity: p.quantity,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReceivedPickRequest {
    pub line_no: i32,
    pub pick_no: i16,
    /// Arrived in good condition, in the line's unit.
    pub received: i64,
    /// Arrived damaged (kept in the `damaged` bucket).
    pub damaged: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReceiveRequest {
    pub expected_version: i32,
    /// Where it is put away; default the branch's first active store location.
    pub location_id: Option<Uuid>,
    /// One per dispatched batch. What is neither received nor damaged is short.
    pub picks: Vec<ReceivedPickRequest>,
}

impl From<&ReceiveRequest> for ReceiveInput {
    fn from(r: &ReceiveRequest) -> Self {
        Self {
            expected_version: r.expected_version,
            location: r.location_id.map(LocationId::from_uuid),
            picks: r
                .picks
                .iter()
                .map(|p| ReceivedPick {
                    line_no: p.line_no,
                    pick_no: p.pick_no,
                    received: p.received,
                    damaged: p.damaged,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ResolveRequest {
    pub expected_version: i32,
    pub line_no: i32,
    pub pick_no: i16,
    pub kind: ResolutionKindDto,
    /// At most the batch's open short quantity, in the line's unit.
    pub quantity: i64,
    /// 1-500 characters.
    pub reason: String,
}

impl From<&ResolveRequest> for ResolveInput {
    fn from(r: &ResolveRequest) -> Self {
        Self {
            expected_version: r.expected_version,
            line_no: r.line_no,
            pick_no: r.pick_no,
            kind: r.kind.into(),
            quantity: r.quantity,
            reason: r.reason.clone(),
        }
    }
}

/// A site at either end of a transfer.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TransferSiteDto {
    pub id: Uuid,
    #[schema(example = "MSA")]
    pub code: String,
    pub name: String,
}

impl From<&Branch> for TransferSiteDto {
    fn from(b: &Branch) -> Self {
        Self {
            id: b.id.as_uuid(),
            code: b.code.clone(),
            name: b.name.clone(),
        }
    }
}

fn precision(p: ExpiryPrecision) -> String {
    match p {
        ExpiryPrecision::Day => "day",
        ExpiryPrecision::Month => "month",
    }
    .into()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TransferPickDto {
    pub pick_no: i16,
    pub batch_id: Uuid,
    pub lot_number: String,
    pub expires_on: String,
    /// `day` or `month`.
    pub expiry_precision: String,
    pub from_location_id: Uuid,
    pub from_location_code: String,
    /// Dispatched, in the line's unit.
    pub quantity: i64,
    /// Set at receipt.
    pub received_quantity: Option<i64>,
    pub damaged_quantity: Option<i64>,
    /// Short quantities settled since: found (received later) and lost (written off).
    pub found_quantity: i64,
    pub lost_quantity: i64,
    /// Short and not yet settled.
    pub open_short: i64,
}

impl TransferPickDto {
    fn named(p: &TransferPick, names: &Names) -> Self {
        Self {
            pick_no: p.pick_no,
            batch_id: p.batch_id.as_uuid(),
            lot_number: p.lot_number.clone(),
            expires_on: p.expires_on.to_string(),
            expiry_precision: precision(p.expiry_precision),
            from_location_id: p.from_location_id.as_uuid(),
            from_location_code: names.location(p.from_location_id).code,
            quantity: p.quantity,
            received_quantity: p.received_quantity,
            damaged_quantity: p.damaged_quantity,
            found_quantity: p.found_quantity,
            lost_quantity: p.lost_quantity,
            open_short: p.open_short(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TransferLineDto {
    pub line_no: i32,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub unit_code: String,
    /// Asked for, in the unit.
    pub quantity: i64,
    /// The quantity in the SKU's base unit.
    pub base_quantity: i64,
    /// Dispatched, in the unit (0 before dispatch).
    pub dispatched: i64,
    /// Cost readers only, fixed at dispatch: the organization's average cost per base unit
    /// then (6 decimals, KES).
    pub average_cost: Option<String>,
    /// Cost readers only: per base unit, the average plus the transfer markup.
    pub transfer_unit_cost: Option<String>,
    /// Cost readers only: one of the line's unit at transfer cost (2 decimals).
    pub transfer_price: Option<String>,
    /// Cost readers only: `transfer_price` × dispatched.
    pub value: Option<String>,
    pub picks: Vec<TransferPickDto>,
}

impl TransferLineDto {
    fn named(l: &TransferLine, names: &Names, costs: bool) -> Self {
        let (stock_code, sku_label) = names.sku(l.sku_id);
        let shown = |d: Option<Decimal>| d.filter(|_| costs).map(|d| d.to_string());
        Self {
            line_no: l.line_no,
            sku_id: l.sku_id.as_uuid(),
            stock_code,
            sku_label,
            unit_code: l.unit_code.clone(),
            quantity: l.quantity,
            base_quantity: l.base_quantity,
            dispatched: l.dispatched(),
            average_cost: shown(l.average_cost),
            transfer_unit_cost: shown(l.transfer_unit_cost),
            transfer_price: l
                .transfer_price
                .filter(|_| costs)
                .map(|d| format!("{d:.2}")),
            value: line_value(l).filter(|_| costs).map(|d| format!("{d:.2}")),
            picks: l
                .picks
                .iter()
                .map(|p| TransferPickDto::named(p, names))
                .collect(),
        }
    }
}

fn line_value(l: &TransferLine) -> Option<Decimal> {
    l.transfer_price
        .and_then(|p| p.checked_mul(Decimal::from(l.dispatched())))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TransferResolutionDto {
    pub id: Uuid,
    pub line_no: i32,
    pub pick_no: i16,
    pub kind: ResolutionKindDto,
    pub quantity: i64,
    pub reason: String,
    /// At the supplying site: out of transit.
    pub sender_posting_id: Uuid,
    /// At the branch, when found.
    pub receipt_posting_id: Option<Uuid>,
    pub resolved_by: Uuid,
    pub resolved_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub resolved_at: OffsetDateTime,
}

impl TransferResolutionDto {
    fn named(r: &TransferResolution, names: &Names) -> Self {
        Self {
            id: r.id.as_uuid(),
            line_no: r.line_no,
            pick_no: r.pick_no,
            kind: r.kind.into(),
            quantity: r.quantity,
            reason: r.reason.clone(),
            sender_posting_id: r.sender_posting_id.as_uuid(),
            receipt_posting_id: r.receipt_posting_id.map(|p| p.as_uuid()),
            resolved_by: r.resolved_by.as_uuid(),
            resolved_by_name: names.user(r.resolved_by),
            resolved_at: r.resolved_at,
        }
    }
}

/// Available stock of a line's SKU at the supplying site, to pick from (soonest expiry first).
#[derive(Debug, Serialize, ToSchema)]
pub struct TransferStockDto {
    pub sku_id: Uuid,
    pub location_id: Uuid,
    pub location_code: String,
    pub batch_id: Uuid,
    pub lot_number: String,
    pub expires_on: String,
    pub expiry_precision: String,
    /// Available, in the SKU's base unit.
    pub base_quantity: i64,
}

impl From<&StockBalance> for TransferStockDto {
    fn from(b: &StockBalance) -> Self {
        Self {
            sku_id: b.sku_id.as_uuid(),
            location_id: b.location_id.as_uuid(),
            location_code: b.location_code.clone(),
            batch_id: b.batch.id.as_uuid(),
            lot_number: b.batch.lot_number.clone(),
            expires_on: b.batch.expires_on.to_string(),
            expiry_precision: precision(b.batch.expiry_precision),
            base_quantity: b.quantity,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TransferDto {
    pub id: Uuid,
    /// Per organization, from 1.
    pub number: i32,
    #[schema(example = "TR-00042")]
    pub reference: String,
    pub from_branch: TransferSiteDto,
    pub to_branch: TransferSiteDto,
    pub status: TransferStatusDto,
    pub note: Option<String>,
    /// Whether average costs, transfer prices and values are shown to this reader.
    pub costs_visible: bool,
    pub lines: Vec<TransferLineDto>,
    /// Cost readers only, once dispatched: the sum of the lines' values (KES).
    pub total_value: Option<String>,
    /// Short and not yet settled, over every batch, in line units.
    pub open_short: i64,
    pub resolutions: Vec<TransferResolutionDto>,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: Uuid,
    pub updated_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<Uuid>,
    pub submitted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub cancelled_by: Option<Uuid>,
    pub cancelled_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub dispatched_by: Option<Uuid>,
    pub dispatched_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub dispatched_at: Option<OffsetDateTime>,
    pub dispatch_posting_id: Option<Uuid>,
    /// The pricing setting the transfer prices were fixed with.
    pub settings_proposal_id: Option<Uuid>,
    pub received_by: Option<Uuid>,
    pub received_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub received_at: Option<OffsetDateTime>,
    pub receiving_location_id: Option<Uuid>,
    pub receiving_location_code: Option<String>,
    pub release_posting_id: Option<Uuid>,
    pub receipt_posting_id: Option<Uuid>,
    /// For a dispatcher of an approved transfer: stock to pick from.
    pub available_stock: Vec<TransferStockDto>,
    /// For a receiver of a dispatched transfer: where it can be put away.
    pub receiving_locations: Vec<LocationDto>,
    /// Send back as `expected_version`.
    pub version: i32,
}

impl TransferDto {
    /// `names` from `medina_application::names::for_transfers`.
    pub fn named(v: TransferView, names: &Names) -> Self {
        let t = v.transfer;
        let costs = v.costs;
        let total = t
            .lines
            .iter()
            .filter_map(line_value)
            .fold(None, |acc: Option<Decimal>, v| {
                Some(acc.unwrap_or_default() + v)
            });
        Self {
            id: t.id.as_uuid(),
            number: t.number,
            reference: reference(t.number),
            from_branch: (&v.from).into(),
            to_branch: (&v.to).into(),
            status: t.status.into(),
            note: t.note.clone(),
            costs_visible: costs,
            lines: t
                .lines
                .iter()
                .map(|l| TransferLineDto::named(l, names, costs))
                .collect(),
            total_value: total.filter(|_| costs).map(|d| format!("{d:.2}")),
            open_short: t.open_short(),
            resolutions: t
                .resolutions
                .iter()
                .map(|r| TransferResolutionDto::named(r, names))
                .collect(),
            created_by: t.created_by.as_uuid(),
            created_by_name: names.user(t.created_by),
            created_at: t.created_at,
            updated_by: t.updated_by.as_uuid(),
            updated_by_name: names.user(t.updated_by),
            updated_at: t.updated_at,
            submitted_by: t.submitted_by.map(|u| u.as_uuid()),
            submitted_by_name: names.user_opt(t.submitted_by),
            submitted_at: t.submitted_at,
            decided_by: t.decided_by.map(|u| u.as_uuid()),
            decided_by_name: names.user_opt(t.decided_by),
            decided_at: t.decided_at,
            decision_comment: t.decision_comment.clone(),
            cancelled_by: t.cancelled_by.map(|u| u.as_uuid()),
            cancelled_by_name: names.user_opt(t.cancelled_by),
            cancelled_at: t.cancelled_at,
            cancel_reason: t.cancel_reason.clone(),
            dispatched_by: t.dispatched_by.map(|u| u.as_uuid()),
            dispatched_by_name: names.user_opt(t.dispatched_by),
            dispatched_at: t.dispatched_at,
            dispatch_posting_id: t.dispatch_posting_id.map(|p| p.as_uuid()),
            settings_proposal_id: t.settings_proposal_id.map(|p| p.as_uuid()),
            received_by: t.received_by.map(|u| u.as_uuid()),
            received_by_name: names.user_opt(t.received_by),
            received_at: t.received_at,
            receiving_location_id: t.receiving_location_id.map(|l| l.as_uuid()),
            receiving_location_code: t.receiving_location_id.map(|l| names.location(l).code),
            release_posting_id: t.release_posting_id.map(|p| p.as_uuid()),
            receipt_posting_id: t.receipt_posting_id.map(|p| p.as_uuid()),
            available_stock: v.stock.iter().map(Into::into).collect(),
            receiving_locations: v.receiving_locations.into_iter().map(Into::into).collect(),
            version: t.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TransferSummaryDto {
    pub id: Uuid,
    pub number: i32,
    #[schema(example = "TR-00042")]
    pub reference: String,
    pub from_branch: TransferSiteDto,
    pub to_branch: TransferSiteDto,
    pub status: TransferStatusDto,
    pub line_count: i64,
    /// Short and not yet settled, in line units.
    pub open_short: i64,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub dispatched_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub received_at: Option<OffsetDateTime>,
    pub version: i32,
}

impl TransferSummaryDto {
    pub fn named(t: TransferSummary, branches: &[Branch], names: &Names) -> Self {
        let site = |id| {
            branches.iter().find(|b| b.id == id).map_or_else(
                || TransferSiteDto {
                    id: id.as_uuid(),
                    code: String::new(),
                    name: String::new(),
                },
                TransferSiteDto::from,
            )
        };
        Self {
            id: t.id.as_uuid(),
            number: t.number,
            reference: reference(t.number),
            from_branch: site(t.from_branch),
            to_branch: site(t.to_branch),
            status: t.status.into(),
            line_count: t.line_count,
            open_short: t.open_short,
            created_by: t.created_by.as_uuid(),
            created_by_name: names.user(t.created_by),
            created_at: t.created_at,
            dispatched_at: t.dispatched_at,
            received_at: t.received_at,
            version: t.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TransferPage {
    pub items: Vec<TransferSummaryDto>,
    /// Pass as `before` for the next (older) page; absent on the last.
    pub next_before: Option<i32>,
}
