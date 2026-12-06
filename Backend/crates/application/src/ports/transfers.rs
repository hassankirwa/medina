//! Stock transfer store (ADR 0014; plan `branch-pricing` phase 3).
//!
//! Every write is one database transaction. Dispatch, receipt and resolution post to the
//! stock ledger inside it (through the same posting service as every other stock change) and
//! receipt moves the receiving branch's own average cost there too.

use std::future::Future;

use medina_domain::inventory::ExpiryPrecision;
use medina_domain::inventory::transfers::{ResolutionKind, TransferStatus, TransferStep};
use medina_domain::settings::PricingSettings;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, OrganizationId, PostingId, SettingProposalId, SkuId, SkuUomId,
    TransferId, TransferResolutionId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::CommandMeta;
use crate::error::AppResult;
use crate::ports::decimal_text;

/// One batch a line was dispatched from, and what became of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferPick {
    pub pick_no: i16,
    pub batch_id: BatchId,
    pub lot_number: String,
    pub expires_on: Date,
    pub expiry_precision: ExpiryPrecision,
    pub from_location_id: LocationId,
    /// In the line's unit.
    pub quantity: i64,
    /// Set at receipt.
    pub received_quantity: Option<i64>,
    pub damaged_quantity: Option<i64>,
    pub found_quantity: i64,
    pub lost_quantity: i64,
}

impl TransferPick {
    /// Still in transit, unresolved: dispatched less what arrived and what was resolved.
    /// Zero before receipt (nothing is short yet).
    pub fn open_short(&self) -> i64 {
        match (self.received_quantity, self.damaged_quantity) {
            (Some(r), Some(d)) => self.quantity - r - d - self.found_quantity - self.lost_quantity,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferLine {
    pub line_no: i32,
    pub sku_id: SkuId,
    pub unit_code: String,
    /// The approved unit version; `None` for the SKU's base unit.
    pub sku_uom_id: Option<SkuUomId>,
    pub base_quantity: i64,
    /// Requested, in the unit.
    pub quantity: i64,
    /// Fixed at dispatch (lines dispatched from at least one batch).
    #[serde(default, with = "decimal_text::option")]
    pub average_cost: Option<Decimal>,
    #[serde(default, with = "decimal_text::option")]
    pub transfer_unit_cost: Option<Decimal>,
    #[serde(default, with = "decimal_text::option")]
    pub transfer_price: Option<Decimal>,
    pub picks: Vec<TransferPick>,
}

impl TransferLine {
    pub fn dispatched(&self) -> i64 {
        self.picks.iter().map(|p| p.quantity).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferResolution {
    pub id: TransferResolutionId,
    pub line_no: i32,
    pub pick_no: i16,
    pub kind: ResolutionKind,
    pub quantity: i64,
    pub reason: String,
    pub sender_posting_id: PostingId,
    pub receipt_posting_id: Option<PostingId>,
    pub resolved_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub resolved_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transfer {
    pub id: TransferId,
    pub number: i32,
    pub from_branch: BranchId,
    pub to_branch: BranchId,
    pub status: TransferStatus,
    pub note: Option<String>,
    pub version: i32,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<UserId>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub decided_by: Option<UserId>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub cancelled_by: Option<UserId>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub dispatched_by: Option<UserId>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub dispatched_at: Option<OffsetDateTime>,
    pub dispatch_posting_id: Option<PostingId>,
    pub settings_proposal_id: Option<SettingProposalId>,
    pub received_by: Option<UserId>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub received_at: Option<OffsetDateTime>,
    pub receiving_location_id: Option<LocationId>,
    pub release_posting_id: Option<PostingId>,
    pub receipt_posting_id: Option<PostingId>,
    pub lines: Vec<TransferLine>,
    pub resolutions: Vec<TransferResolution>,
}

impl Transfer {
    /// Short quantities still unresolved, in sale units, over every line.
    pub fn open_short(&self) -> i64 {
        self.lines
            .iter()
            .flat_map(|l| &l.picks)
            .map(TransferPick::open_short)
            .sum()
    }

    /// Whoever drafted, edited or submitted it: never its approver.
    pub fn is_maker(&self, user: UserId) -> bool {
        self.created_by == user || self.updated_by == user || self.submitted_by == Some(user)
    }
}

/// A transfer in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferSummary {
    pub id: TransferId,
    pub number: i32,
    pub from_branch: BranchId,
    pub to_branch: BranchId,
    pub status: TransferStatus,
    pub line_count: i64,
    pub open_short: i64,
    pub created_by: UserId,
    pub created_at: OffsetDateTime,
    pub dispatched_at: Option<OffsetDateTime>,
    pub received_at: Option<OffsetDateTime>,
    pub version: i32,
}

/// A line as asked for: a SKU in one of its units (an approved unit, or its base unit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTransferLine {
    pub sku: SkuId,
    pub unit_code: String,
    pub quantity: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTransfer {
    pub from: BranchId,
    pub to: BranchId,
    pub note: Option<String>,
    pub lines: Vec<NewTransferLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferPatch {
    pub expected_version: i32,
    /// `Some(None)` clears the note.
    pub note: Option<Option<String>>,
    pub lines: Option<Vec<NewTransferLine>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferStepInput {
    pub step: TransferStep,
    pub expected_version: i32,
    /// Required to reject and to cancel.
    pub comment: Option<String>,
}

/// Part of a line taken from one batch at one of the sender's locations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickInput {
    pub line_no: i32,
    pub batch: BatchId,
    pub location: LocationId,
    /// In the line's unit.
    pub quantity: i64,
}

/// The pricing setting in force, which fixes the transfer prices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PricingInForce {
    pub version: SettingProposalId,
    pub settings: PricingSettings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchInput {
    pub expected_version: i32,
    pub picks: Vec<PickInput>,
}

/// What arrived of one dispatched batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedPick {
    pub line_no: i32,
    pub pick_no: i16,
    pub received: i64,
    pub damaged: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveInput {
    pub expected_version: i32,
    /// Where it is put at the branch; default its first active store or warehouse location.
    pub location: Option<LocationId>,
    /// One per dispatched batch.
    pub picks: Vec<ReceivedPick>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveInput {
    pub expected_version: i32,
    pub line_no: i32,
    pub pick_no: i16,
    pub kind: ResolutionKind,
    pub quantity: i64,
    pub reason: String,
}

/// Which transfers to list, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TransferFilter {
    pub status: Option<TransferStatus>,
    /// Sent from or to this site.
    pub branch: Option<BranchId>,
    /// Only those with a short quantity still unresolved.
    pub open_short: bool,
    /// Sites the reader may see: a transfer shows when either end is one of them.
    pub visible: Option<Vec<BranchId>>,
    /// Older than this number.
    pub before: Option<i32>,
    pub limit: u32,
}

/// A branch's own cost of a SKU (decision Q2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchCost {
    pub branch: BranchId,
    pub sku: SkuId,
    /// Per base unit.
    pub average_cost: Decimal,
    pub last_unit_cost: Decimal,
    pub last_transfer_id: TransferId,
}

pub trait TransferStore: Send + Sync {
    fn create_transfer(
        &self,
        meta: &CommandMeta,
        new: &NewTransfer,
    ) -> impl Future<Output = AppResult<Transfer>> + Send;

    fn update_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        patch: &TransferPatch,
    ) -> impl Future<Output = AppResult<Transfer>> + Send;

    /// Submit, approve, reject or cancel; the caller has checked who may.
    fn step_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        step: &TransferStepInput,
    ) -> impl Future<Output = AppResult<Transfer>> + Send;

    /// Posts the dispatch at the sender and fixes the transfer prices.
    fn dispatch_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        input: &DispatchInput,
        pricing: &PricingInForce,
    ) -> impl Future<Output = AppResult<Transfer>> + Send;

    /// Posts the receipt at both sites and moves the branch's own cost.
    fn receive_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        input: &ReceiveInput,
        pricing: &PricingInForce,
    ) -> impl Future<Output = AppResult<Transfer>> + Send;

    /// Settles part of a batch's short quantity: found (received now) or lost.
    fn resolve_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        input: &ResolveInput,
        pricing: &PricingInForce,
    ) -> impl Future<Output = AppResult<Transfer>> + Send;

    fn get_transfer(
        &self,
        organization: OrganizationId,
        id: TransferId,
    ) -> impl Future<Output = AppResult<Option<Transfer>>> + Send;

    fn list_transfers(
        &self,
        organization: OrganizationId,
        filter: &TransferFilter,
    ) -> impl Future<Output = AppResult<Vec<TransferSummary>>> + Send;

    /// Branches' own costs of these SKUs (all branches when `branches` is empty).
    fn branch_costs(
        &self,
        organization: OrganizationId,
        skus: &[SkuId],
        branches: &[BranchId],
    ) -> impl Future<Output = AppResult<Vec<BranchCost>>> + Send;
}
