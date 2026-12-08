//! Stock reservation use cases (slice 2, ADR 0015).
//!
//! Reserving, releasing and changing a hold need `sales.order.confirm` at the selling site;
//! consuming (picking) needs `inventory.issue.post` there; reading availability needs
//! `inventory.stock.read`. Sales orders (Phase 2) call these inside their own commands.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use medina_domain::identity::Permission;
use medina_domain::inventory::MAX_QUANTITY;
use medina_domain::inventory::reservations::{
    MAX_RESERVE_LINES, ReservationError, ReservationHold, check_hold, check_release_reason,
    check_source_kind,
};
use medina_domain::shared::ids::{BatchId, BranchId, LocationId, SkuId};
use time::OffsetDateTime;

use crate::context::CommandMeta;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::jobs::{HandlerFuture, JobFailure, JobHandler};
use crate::organization::get_branch;
use crate::ports::jobs::ClaimedJob;
use crate::ports::reservations::{
    LineReservation, Reservation, ReservationSource, ReservationStore, ReserveRequest,
    SkuAvailability,
};
use crate::ports::store::OrganizationStore;

/// Job kind that lets go of holds that ran out (BD-08). The payload names the source, for the
/// log only: each run expires every hold that is due.
pub const RESERVATION_EXPIRY_JOB: &str = "inventory.reservations.expire";

fn reservation_field(e: &ReservationError) -> AppError {
    AppError::field(e.field, e.message)
}

/// Checks a request before the store reads anything.
pub fn validate_request(request: &ReserveRequest, now: OffsetDateTime) -> AppResult<()> {
    check_source_kind(&request.source.kind).map_err(|e| reservation_field(&e))?;
    check_hold(request.hold, now).map_err(|e| reservation_field(&e))?;
    if request.lines.is_empty() {
        return Err(AppError::field("lines", "at least one line"));
    }
    if request.lines.len() > MAX_RESERVE_LINES {
        return Err(AppError::field("lines", "at most 500 lines"));
    }
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, l) in request.lines.iter().enumerate() {
        if !(1..=10_000).contains(&l.line) {
            errors.push(FieldError {
                field: format!("lines[{i}].line"),
                message: "between 1 and 10000".into(),
            });
        } else if !seen.insert(l.line) {
            errors.push(FieldError {
                field: format!("lines[{i}].line"),
                message: "each line once".into(),
            });
        }
        if !(1..=MAX_QUANTITY).contains(&l.base_quantity) {
            errors.push(FieldError {
                field: format!("lines[{i}].base_quantity"),
                message: "a whole number of base units above zero".into(),
            });
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::Validation(errors))
    }
}

/// Reserves each line at the selling site, earliest expiry first; a line without enough free
/// stock is reserved in part and its shortfall returned.
pub async fn reserve_stock<S: ReservationStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    request: &ReserveRequest,
) -> AppResult<Vec<LineReservation>> {
    get_branch(store, principal, request.site).await?;
    principal.require_at(Permission::OrderConfirm, request.site)?;
    validate_request(request, OffsetDateTime::now_utc())?;
    store.reserve(meta, request).await
}

/// The sites a source's active reservations are at; the caller needs `permission` at each.
async fn source_sites<S: ReservationStore>(
    store: &S,
    principal: &Principal,
    source: &ReservationSource,
    permission: Permission,
) -> AppResult<Vec<Reservation>> {
    check_source_kind(&source.kind).map_err(|e| reservation_field(&e))?;
    let held = store
        .source_reservations(principal.organization_id(), source)
        .await?;
    let sites: BTreeSet<BranchId> = held.iter().map(|r| r.site).collect();
    for site in sites {
        principal.require_at(permission, site)?;
    }
    Ok(held)
}

/// Releases a source's active reservations (one line, or all) with a reason. Releasing what
/// is already released returns nothing and changes nothing.
pub async fn release_reservations<S: ReservationStore>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    source: &ReservationSource,
    line: Option<i32>,
    reason: &str,
) -> AppResult<Vec<Reservation>> {
    check_release_reason(reason).map_err(|e| reservation_field(&e))?;
    source_sites(store, principal, source, Permission::OrderConfirm).await?;
    store.release(meta, source, line, reason.trim()).await
}

/// Changes the hold of a source's active reservations: to a later time (an approval still
/// waiting), or until released (the order was confirmed).
pub async fn extend_reservations<S: ReservationStore>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    source: &ReservationSource,
    hold: ReservationHold,
) -> AppResult<Vec<Reservation>> {
    check_hold(hold, OffsetDateTime::now_utc()).map_err(|e| reservation_field(&e))?;
    source_sites(store, principal, source, Permission::OrderConfirm).await?;
    store.extend(meta, source, hold).await
}

/// Takes picked stock out of a line's reservations, so the issue that follows in the same
/// transaction is not refused as reserved (slice 3).
#[allow(clippy::too_many_arguments)]
pub async fn consume_reservation<S: ReservationStore>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    source: &ReservationSource,
    line: i32,
    location: LocationId,
    batch: BatchId,
    base_quantity: i64,
) -> AppResult<Vec<Reservation>> {
    if !(1..=MAX_QUANTITY).contains(&base_quantity) {
        return Err(AppError::field(
            "base_quantity",
            "a whole number of base units above zero",
        ));
    }
    let held = source_sites(store, principal, source, Permission::IssuePost).await?;
    if held.is_empty() {
        return Err(AppError::NotFound("reservation"));
    }
    store
        .consume(meta, source, line, location, batch, base_quantity)
        .await
}

/// Sellable stock, reserved and available to promise at a site for each SKU asked for (zero
/// where there is none). Needs `inventory.stock.read` there.
pub async fn site_availability<S: ReservationStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    site: BranchId,
    skus: &[SkuId],
) -> AppResult<BTreeMap<SkuId, SkuAvailability>> {
    get_branch(store, principal, site).await?;
    principal.require_at(Permission::StockRead, site)?;
    let mut out: BTreeMap<SkuId, SkuAvailability> = skus
        .iter()
        .map(|s| {
            (
                *s,
                SkuAvailability {
                    sku_id: *s,
                    available: 0,
                    reserved: 0,
                    available_to_promise: 0,
                    batches: Vec::new(),
                },
            )
        })
        .collect();
    if skus.is_empty() {
        return Ok(out);
    }
    for found in store
        .availability(principal.organization_id(), site, skus)
        .await?
    {
        if let Some(entry) = out.get_mut(&found.sku_id) {
            *entry = found;
        }
    }
    Ok(out)
}

/// Runs the expiry for the worker: every hold that is due is let go and audited. Safe to run
/// again (nothing left to expire is success).
pub struct ReservationExpiryHandler<S> {
    store: S,
}

impl<S> ReservationExpiryHandler<S> {
    pub fn new(store: S) -> Arc<Self> {
        Arc::new(Self { store })
    }
}

impl<S: ReservationStore + 'static> ReservationExpiryHandler<S> {
    async fn run(&self, _job: &ClaimedJob) -> Result<(), JobFailure> {
        match self.store.expire_due().await {
            Ok(expired) => {
                for e in &expired {
                    tracing::info!(
                        organization = %e.organization, source_kind = %e.source.kind,
                        source_id = %e.source.id, reservations = e.reservations.len(),
                        base_quantity = e.base_quantity, "reservation hold expired"
                    );
                }
                Ok(())
            }
            Err(e) => Err(JobFailure::transient(e.to_string())),
        }
    }
}

impl<S: ReservationStore + 'static> JobHandler for ReservationExpiryHandler<S> {
    fn kind(&self) -> &'static str {
        RESERVATION_EXPIRY_JOB
    }

    fn handle<'a>(&'a self, job: &'a ClaimedJob) -> HandlerFuture<'a> {
        Box::pin(self.run(job))
    }
}

#[cfg(test)]
mod tests {
    use medina_domain::inventory::reservations::AWAITING_APPROVAL_HOLD;
    use uuid::Uuid;

    use super::*;
    use crate::ports::reservations::{ReserveLine, SALES_ORDER_SOURCE};

    fn request(lines: Vec<ReserveLine>, hold: ReservationHold) -> ReserveRequest {
        ReserveRequest {
            site: BranchId::new(),
            source: ReservationSource {
                kind: SALES_ORDER_SOURCE.into(),
                id: Uuid::now_v7(),
            },
            lines,
            hold,
        }
    }

    fn line(line: i32, qty: i64) -> ReserveLine {
        ReserveLine {
            line,
            sku: SkuId::new(),
            base_quantity: qty,
        }
    }

    fn fields(e: AppError) -> Vec<String> {
        match e {
            AppError::Validation(f) => f.into_iter().map(|f| f.field).collect(),
            other => panic!("expected validation, got {other:?}"),
        }
    }

    #[test]
    fn requests_are_checked_line_by_line() {
        let now = OffsetDateTime::now_utc();
        assert!(
            validate_request(
                &request(vec![line(1, 5)], ReservationHold::UntilReleased),
                now
            )
            .is_ok()
        );
        let bad = request(
            vec![line(1, 0), line(1, 5), line(0, 1)],
            ReservationHold::UntilReleased,
        );
        assert_eq!(
            fields(validate_request(&bad, now).expect_err("refused")),
            vec!["lines[0].base_quantity", "lines[1].line", "lines[2].line"]
        );
        let empty = request(vec![], ReservationHold::UntilReleased);
        assert_eq!(
            fields(validate_request(&empty, now).expect_err("refused")),
            vec!["lines"]
        );
    }

    #[test]
    fn a_timed_hold_ends_in_the_future() {
        let now = OffsetDateTime::now_utc();
        let past = request(vec![line(1, 5)], ReservationHold::Until(now));
        assert_eq!(
            fields(validate_request(&past, now).expect_err("refused")),
            vec!["expires_at"]
        );
        let ok = request(
            vec![line(1, 5)],
            ReservationHold::Until(now + AWAITING_APPROVAL_HOLD),
        );
        assert!(validate_request(&ok, now).is_ok());
    }
}
