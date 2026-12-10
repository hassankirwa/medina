//! Stock reservations store (slice 2, ADR 0015).
//!
//! A reservation claims available stock of one batch at one location for one document line.
//! Reserving, consuming and every posting that takes available stock hold the same stock lock
//! (per organization, site and SKU), so a claim and an issue can never both take the last units.

use medina_domain::inventory::reservations::{ReservationHold, ReservationStatus};
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, OrganizationId, ReservationId, SkuId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// The source kind of a sales order line's reservations.
pub const SALES_ORDER_SOURCE: &str = "sales_order";

/// The document a reservation is for.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ReservationSource {
    /// `sales_order`… (lower case, digits and `_`).
    pub kind: String,
    pub id: Uuid,
}

/// One line to reserve: `base_quantity` base units of `sku`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReserveLine {
    /// The document's line number (1…).
    pub line: i32,
    pub sku: SkuId,
    pub base_quantity: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReserveRequest {
    /// The selling site: stock is reserved at its store locations only.
    pub site: BranchId,
    pub source: ReservationSource,
    pub lines: Vec<ReserveLine>,
    pub hold: ReservationHold,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    pub id: ReservationId,
    pub site: BranchId,
    pub location_id: LocationId,
    pub sku_id: SkuId,
    pub batch_id: BatchId,
    pub base_quantity: i64,
    pub consumed_quantity: i64,
    pub source: ReservationSource,
    pub source_line: i32,
    pub status: ReservationStatus,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub released_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub released_at: Option<OffsetDateTime>,
    pub release_reason: Option<String>,
    pub version: i32,
}

impl Reservation {
    /// Base units this reservation still holds.
    pub fn open(&self) -> i64 {
        if self.status == ReservationStatus::Active {
            self.base_quantity - self.consumed_quantity
        } else {
            0
        }
    }
}

/// What one line got: reserved (in FEFO slices) and short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineReservation {
    pub line: i32,
    pub sku_id: SkuId,
    pub requested: i64,
    pub reserved: i64,
    /// Not reserved: not enough free stock. The caller backorders or cancels it.
    pub short: i64,
    pub reservations: Vec<Reservation>,
}

/// One batch at one location: what is there and what is promised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchAvailability {
    pub location_id: LocationId,
    pub batch_id: BatchId,
    pub expires_on: Date,
    /// Base units in the available bucket.
    pub available: i64,
    pub reserved: i64,
    /// `available - reserved`, never below zero.
    pub available_to_promise: i64,
}

/// One SKU at one site, sellable stock only (available bucket of batches not expired at the
/// site's local date, at active store locations).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkuAvailability {
    pub sku_id: SkuId,
    pub available: i64,
    pub reserved: i64,
    pub available_to_promise: i64,
    /// Earliest expiry first (the order stock is reserved in).
    pub batches: Vec<BatchAvailability>,
}

/// Reservations the expiry job let go in one organization, for one source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiredHold {
    pub organization: OrganizationId,
    pub source: ReservationSource,
    pub reservations: Vec<ReservationId>,
    pub base_quantity: i64,
}

pub trait ReservationStore: Send + Sync {
    /// Reserves each line FEFO at the site under the stock lock; a line short of free stock is
    /// reserved in part. One transaction; a retry with the same idempotency key replays.
    fn reserve(
        &self,
        meta: &CommandMeta,
        request: &ReserveRequest,
    ) -> impl Future<Output = AppResult<Vec<LineReservation>>> + Send;

    /// Releases the source's active reservations (of one line, or all), with a reason. Returns
    /// those released; none is not an error (releasing twice is safe).
    fn release(
        &self,
        meta: &CommandMeta,
        source: &ReservationSource,
        line: Option<i32>,
        reason: &str,
    ) -> impl Future<Output = AppResult<Vec<Reservation>>> + Send;

    /// Sets the hold of the source's active reservations. Returns those changed.
    fn extend(
        &self,
        meta: &CommandMeta,
        source: &ReservationSource,
        hold: ReservationHold,
    ) -> impl Future<Output = AppResult<Vec<Reservation>>> + Send;

    /// Takes `base_quantity` from the line's active reservations of `batch` at `location`,
    /// oldest first (picking, slice 3). Refused when they hold less.
    fn consume(
        &self,
        meta: &CommandMeta,
        source: &ReservationSource,
        line: i32,
        location: LocationId,
        batch: BatchId,
        base_quantity: i64,
    ) -> impl Future<Output = AppResult<Vec<Reservation>>> + Send;

    /// Every reservation of a source, by line then creation.
    fn source_reservations(
        &self,
        organization: OrganizationId,
        source: &ReservationSource,
    ) -> impl Future<Output = AppResult<Vec<Reservation>>> + Send;

    /// Sellable stock, reserved and available to promise of each SKU at the site, with its
    /// batches. A SKU with nothing there is left out.
    fn availability(
        &self,
        organization: OrganizationId,
        site: BranchId,
        skus: &[SkuId],
    ) -> impl Future<Output = AppResult<Vec<SkuAvailability>>> + Send;

    /// Marks every active reservation whose hold ended at or before now as expired, in every
    /// organization, auditing as the worker. Safe to run any number of times.
    fn expire_due(&self) -> impl Future<Output = AppResult<Vec<ExpiredHold>>> + Send;
}
