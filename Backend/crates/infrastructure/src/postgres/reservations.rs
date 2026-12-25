//! Stock reservations store (slice 2, ADR 0015).
//!
//! The stock lock ([`lock_stock`]: organization, site, SKU) is taken by reserving, consuming and
//! by every posting that takes available stock (`inventory::write_entries`), always in SKU order
//! and all of them before any balance row lock. Reserving then locks the SKUs' available balances
//! at the site in balance key order (location, SKU, batch, as postings and receipts do), reads what is already claimed on them, allocates FEFO and inserts the claims;
//! the database re-checks every claim against its balance (`stock_reservations_within_available`)
//! and every posting against the claims (`stock_reserved`).

use std::collections::{BTreeMap, BTreeSet};

use medina_application::context::CommandMeta;
use medina_application::ports::reservations::{
    BatchAvailability, ExpiredHold, LineReservation, Reservation, ReservationSource,
    ReservationStore, ReserveRequest, SkuAvailability,
};
use medina_application::reservations::RESERVATION_EXPIRY_JOB;
use medina_application::{AppError, AppResult};
use medina_domain::inventory::reservations::{
    Candidate, ReservationHold, ReservationStatus, allocate_fefo, consume_from,
};
use medina_domain::shared::ids::{
    AuditEventId, BatchId, BranchId, LocationId, OrganizationId, ReservationId, SkuId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use super::PgDirectory;
use super::jobs::{NewJob, PgJobQueue};
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, constraint, db};

const RESERVE_SCOPE: &str = "inventory.reserve";
const RELEASE_SCOPE: &str = "inventory.reservation.release";
const EXTEND_SCOPE: &str = "inventory.reservation.extend";
const CONSUME_SCOPE: &str = "inventory.reservation.consume";

/// The label the expiry job audits under.
const WORKER_LABEL: &str = "medina-worker: reservation expiry";

/// Serializes everything that claims or takes available stock of one SKU at one site.
pub(crate) async fn lock_stock(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
    sku: SkuId,
) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("stock_sku:{org}:{site}:{sku}"))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    Ok(())
}

/// Open quantity claimed on one balance by active reservations (0 for an expired batch).
pub(crate) async fn balance_reserved(
    conn: &mut PgConnection,
    org: OrganizationId,
    location: LocationId,
    sku: SkuId,
    batch: BatchId,
) -> AppResult<i64> {
    sqlx::query_scalar("SELECT balance_reserved($1, $2, $3, $4)")
        .bind(org.as_uuid())
        .bind(location.as_uuid())
        .bind(sku.as_uuid())
        .bind(batch.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)
}

/// Errors the database raises for reservation rules.
pub(crate) fn reservation_error(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, name)) if name == "stock_reservations_within_available" => {
            AppError::Precondition {
                code: "INSUFFICIENT_STOCK",
                message: "not enough free stock for this reservation".into(),
            }
        }
        Some((_, name)) if name == "stock_reserved" => stock_reserved(None),
        _ => db(e),
    }
}

/// A posting would take stock that is reserved for orders.
pub(crate) fn stock_reserved(detail: Option<String>) -> AppError {
    AppError::Precondition {
        code: "STOCK_RESERVED",
        message: detail.unwrap_or_else(|| {
            "this stock is reserved for orders; release the reservation or take other stock".into()
        }),
    }
}

const COLUMNS: &str = "id, branch_id, location_id, sku_id, batch_id, base_quantity, \
     consumed_quantity, source_kind, source_id, source_line, status::text AS status, expires_at, \
     created_by, created_at, released_by, released_at, release_reason, version";

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse()
        .map_err(|e| AppError::internal(format!("stored reservation is invalid: {e}")))
}

fn reservation_row(row: &PgRow) -> AppResult<Reservation> {
    let status: String = row.try_get("status").map_err(db)?;
    Ok(Reservation {
        id: ReservationId::from_uuid(row.try_get("id").map_err(db)?),
        site: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
        location_id: LocationId::from_uuid(row.try_get("location_id").map_err(db)?),
        sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
        batch_id: BatchId::from_uuid(row.try_get("batch_id").map_err(db)?),
        base_quantity: row.try_get("base_quantity").map_err(db)?,
        consumed_quantity: row.try_get("consumed_quantity").map_err(db)?,
        source: ReservationSource {
            kind: row.try_get("source_kind").map_err(db)?,
            id: row.try_get("source_id").map_err(db)?,
        },
        source_line: row.try_get("source_line").map_err(db)?,
        status: stored::<ReservationStatus>(&status)?,
        expires_at: row.try_get("expires_at").map_err(db)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        released_by: row
            .try_get::<Option<Uuid>, _>("released_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        released_at: row.try_get("released_at").map_err(db)?,
        release_reason: row.try_get("release_reason").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
    })
}

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("stock is reserved by a signed-in person".into()))
}

/// The selling site must be an active branch of the organization.
async fn check_site(conn: &mut PgConnection, org: OrganizationId, site: BranchId) -> AppResult<()> {
    let active: Option<bool> =
        sqlx::query_scalar("SELECT active FROM branches WHERE organization_id = $1 AND id = $2")
            .bind(org.as_uuid())
            .bind(site.as_uuid())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?;
    match active {
        Some(true) => Ok(()),
        Some(false) => Err(AppError::field("site", "the site is inactive")),
        None => Err(AppError::NotFound("site")),
    }
}

/// Locks the SKUs' sellable balances at the site and reads what each holds: the available
/// bucket, of batches not expired at the site's local date, at active store locations. One
/// statement locks them in balance key order (location, SKU, batch), the order every posting
/// locks balances in, so reserving never waits for a balance row out of that order.
async fn candidates(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
    skus: &BTreeSet<SkuId>,
) -> AppResult<BTreeMap<SkuId, Vec<Candidate>>> {
    let rows = sqlx::query(
        "SELECT s.location_id, l.code AS location_code, s.sku_id, s.batch_id, b.expires_on,
                s.quantity
         FROM stock_balances s
         JOIN locations l ON l.id = s.location_id
         JOIN batches b ON b.id = s.batch_id
         JOIN branches br ON br.id = s.branch_id
         WHERE s.organization_id = $1 AND s.branch_id = $2 AND s.sku_id = ANY($3)
           AND s.bucket = 'available' AND s.quantity > 0
           AND l.active AND l.location_type NOT IN ('transit', 'dispatch')
           AND b.expires_on > (now() AT TIME ZONE br.timezone)::date
         ORDER BY s.location_id, s.sku_id, s.batch_id
         FOR UPDATE OF s",
    )
    .bind(org.as_uuid())
    .bind(site.as_uuid())
    .bind(skus.iter().map(|s| s.as_uuid()).collect::<Vec<_>>())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut out: BTreeMap<SkuId, Vec<Candidate>> = skus.iter().map(|s| (*s, Vec::new())).collect();
    for r in &rows {
        let sku = SkuId::from_uuid(r.try_get("sku_id").map_err(db)?);
        let location = LocationId::from_uuid(r.try_get("location_id").map_err(db)?);
        let batch = BatchId::from_uuid(r.try_get("batch_id").map_err(db)?);
        // Claims are read once the balances are locked, so none is added meanwhile.
        let reserved = balance_reserved(&mut *conn, org, location, sku, batch).await?;
        out.entry(sku).or_default().push(Candidate {
            location,
            location_code: r.try_get("location_code").map_err(db)?,
            batch,
            expires_on: r.try_get("expires_on").map_err(db)?,
            available: r.try_get("quantity").map_err(db)?,
            reserved,
        });
    }
    Ok(out)
}

/// Takes the stock locks of `skus` at the site (SKU order, before any balance row) and returns
/// the base units free to reserve of each now (sellable balances less what is claimed). The
/// caller keeps the locks until it commits, so a reservation made next in the same transaction
/// gets exactly this.
pub(crate) async fn lock_and_free(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
    skus: &BTreeSet<SkuId>,
) -> AppResult<BTreeMap<SkuId, i64>> {
    for sku in skus {
        lock_stock(&mut *conn, org, site, *sku).await?;
    }
    Ok(candidates(&mut *conn, org, site, skus)
        .await?
        .into_iter()
        .map(|(sku, found)| {
            let free = found
                .iter()
                .map(|c| (c.available - c.reserved).max(0))
                .sum();
            (sku, free)
        })
        .collect())
}

/// Schedules the expiry job for a hold that ends at `at` (once per source and time).
async fn schedule_expiry(
    conn: &mut PgConnection,
    source: &ReservationSource,
    at: OffsetDateTime,
) -> AppResult<()> {
    PgJobQueue::enqueue(
        &mut *conn,
        &NewJob {
            dedupe_key: Some(format!(
                "reservation_expiry:{}:{}:{}",
                source.kind,
                source.id,
                at.unix_timestamp_nanos() / 1_000_000
            )),
            run_after: Some(at),
            ..NewJob::new(
                RESERVATION_EXPIRY_JOB,
                json!({"source_kind": source.kind, "source_id": source.id}),
            )
        },
    )
    .await
    .map_err(db)?;
    Ok(())
}

/// Reserves inside the caller's transaction (the sales order's confirmation), after the caller
/// has checked the permission and claimed any idempotency key.
pub(crate) async fn reserve_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    actor: UserId,
    request: &ReserveRequest,
) -> AppResult<Vec<LineReservation>> {
    let org = meta.organization_id;
    check_site(&mut *conn, org, request.site).await?;
    let skus: BTreeSet<SkuId> = request.lines.iter().map(|l| l.sku).collect();
    let known: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM skus WHERE organization_id = $1 AND id = ANY($2)")
            .bind(org.as_uuid())
            .bind(skus.iter().map(|s| s.as_uuid()).collect::<Vec<_>>())
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?;
    if let Some((i, _)) = request
        .lines
        .iter()
        .enumerate()
        .find(|(_, l)| !known.contains(&l.sku.as_uuid()))
    {
        return Err(AppError::field(format!("lines[{i}].sku_id"), "no such SKU"));
    }

    // Every stock lock first (SKU order), then the balances in key order: a SKU's stock lock is
    // never awaited while a balance row is held.
    for sku in &skus {
        lock_stock(&mut *conn, org, request.site, *sku).await?;
    }
    let mut stock = candidates(&mut *conn, org, request.site, &skus).await?;

    let expires_at = request.hold.expires_at();
    let mut out = Vec::with_capacity(request.lines.len());
    for line in &request.lines {
        let pool = stock
            .get_mut(&line.sku)
            .ok_or_else(|| AppError::internal("a SKU's stock was not read"))?;
        let allocation = allocate_fefo(pool, line.base_quantity);
        let mut reservations = Vec::with_capacity(allocation.allocations.len());
        for a in &allocation.allocations {
            let row = sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO stock_reservations (id, organization_id, branch_id, location_id,
                     sku_id, batch_id, base_quantity, source_kind, source_id, source_line,
                     expires_at, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
                 RETURNING {COLUMNS}"
            )))
            .bind(ReservationId::new().as_uuid())
            .bind(org.as_uuid())
            .bind(request.site.as_uuid())
            .bind(a.location.as_uuid())
            .bind(line.sku.as_uuid())
            .bind(a.batch.as_uuid())
            .bind(a.quantity)
            .bind(&request.source.kind)
            .bind(request.source.id)
            .bind(line.line)
            .bind(expires_at)
            .bind(actor.as_uuid())
            .fetch_one(&mut *conn)
            .await
            .map_err(reservation_error)?;
            reservations.push(reservation_row(&row)?);
        }
        out.push(LineReservation {
            line: line.line,
            sku_id: line.sku,
            requested: line.base_quantity,
            reserved: allocation.reserved(),
            short: allocation.short,
            reservations,
        });
    }
    if let Some(at) = expires_at {
        schedule_expiry(&mut *conn, &request.source, at).await?;
    }
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "inventory.reservation.reserved",
            object_type: request.source.kind.as_str(),
            object_id: Some(request.source.id),
            reason: None,
            changes: json!({
                "site": request.site,
                "expires_at": expires_at.map(|t| t.unix_timestamp()),
                "lines": out.iter().map(|l| json!({
                    "line": l.line, "sku_id": l.sku_id, "requested": l.requested,
                    "reserved": l.reserved, "short": l.short,
                    "batches": l.reservations.iter().map(|r| json!({
                        "location_id": r.location_id, "batch_id": r.batch_id,
                        "base_quantity": r.base_quantity,
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            }),
        },
    )
    .await?;
    Ok(out)
}

/// Releases inside the caller's transaction (an order cancelled, a line cancelled).
pub(crate) async fn release_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    actor: UserId,
    source: &ReservationSource,
    line: Option<i32>,
    reason: &str,
) -> AppResult<Vec<Reservation>> {
    let org = meta.organization_id;
    let released = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE stock_reservations
         SET status = 'released', released_by = $5, released_at = now(), release_reason = $6,
             version = version + 1
         WHERE organization_id = $1 AND source_kind = $2 AND source_id = $3
           AND ($4::integer IS NULL OR source_line = $4) AND status = 'active'
         RETURNING {COLUMNS}"
    )))
    .bind(org.as_uuid())
    .bind(&source.kind)
    .bind(source.id)
    .bind(line)
    .bind(actor.as_uuid())
    .bind(reason)
    .fetch_all(&mut *conn)
    .await
    .map_err(reservation_error)?
    .iter()
    .map(reservation_row)
    .collect::<AppResult<Vec<_>>>()?;
    if !released.is_empty() {
        audit_meta(
            &mut *conn,
            meta,
            AuditEntry {
                action: "inventory.reservation.released",
                object_type: source.kind.as_str(),
                object_id: Some(source.id),
                reason: Some(reason),
                changes: json!({
                    "line": line,
                    "reservations": released.iter().map(|r| json!({
                        "id": r.id, "line": r.source_line, "batch_id": r.batch_id,
                        "location_id": r.location_id,
                        "released": r.base_quantity - r.consumed_quantity,
                    })).collect::<Vec<_>>(),
                }),
            },
        )
        .await?;
    }
    Ok(released)
}

/// Changes the hold inside the caller's transaction (an approval, an extension).
pub(crate) async fn extend_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    source: &ReservationSource,
    hold: ReservationHold,
) -> AppResult<Vec<Reservation>> {
    let org = meta.organization_id;
    let until = hold.expires_at();
    let changed = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE stock_reservations SET expires_at = $4, version = version + 1
         WHERE organization_id = $1 AND source_kind = $2 AND source_id = $3
           AND status = 'active'
         RETURNING {COLUMNS}"
    )))
    .bind(org.as_uuid())
    .bind(&source.kind)
    .bind(source.id)
    .bind(until)
    .fetch_all(&mut *conn)
    .await
    .map_err(reservation_error)?
    .iter()
    .map(reservation_row)
    .collect::<AppResult<Vec<_>>>()?;
    if changed.is_empty() {
        return Ok(changed);
    }
    if let Some(at) = until {
        schedule_expiry(&mut *conn, source, at).await?;
    }
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "inventory.reservation.extended",
            object_type: source.kind.as_str(),
            object_id: Some(source.id),
            reason: None,
            changes: json!({
                "expires_at": until.map(|t| t.unix_timestamp()),
                "reservations": changed.len(),
            }),
        },
    )
    .await?;
    Ok(changed)
}

/// Consumes inside the caller's transaction, before it posts the issue (slice 3 picking).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn consume_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    actor: UserId,
    source: &ReservationSource,
    line: i32,
    location: LocationId,
    batch: BatchId,
    base_quantity: i64,
) -> AppResult<Vec<Reservation>> {
    let org = meta.organization_id;
    let held = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM stock_reservations
         WHERE organization_id = $1 AND source_kind = $2 AND source_id = $3 AND source_line = $4
           AND location_id = $5 AND batch_id = $6 AND status = 'active'
         ORDER BY created_at, id"
    )))
    .bind(org.as_uuid())
    .bind(&source.kind)
    .bind(source.id)
    .bind(line)
    .bind(location.as_uuid())
    .bind(batch.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(reservation_row)
    .collect::<AppResult<Vec<_>>>()?;
    let Some(first) = held.first() else {
        return Err(AppError::NotFound("reservation"));
    };
    lock_stock(&mut *conn, org, first.site, first.sku_id).await?;
    // Read again under the lock, locking the rows themselves.
    let held = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM stock_reservations
         WHERE id = ANY($1) AND status = 'active'
         ORDER BY created_at, id
         FOR UPDATE"
    )))
    .bind(held.iter().map(|r| r.id.as_uuid()).collect::<Vec<_>>())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(reservation_row)
    .collect::<AppResult<Vec<_>>>()?;
    let open: Vec<i64> = held.iter().map(Reservation::open).collect();
    let Some(takes) = consume_from(&open, base_quantity) else {
        return Err(AppError::Precondition {
            code: "RESERVATION_SHORT",
            message: format!(
                "line {line} holds {} base units of this batch here, {base_quantity} picked",
                open.iter().sum::<i64>()
            ),
        });
    };
    let mut changed = Vec::new();
    for (r, take) in held.iter().zip(takes) {
        if take == 0 {
            continue;
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE stock_reservations
             SET consumed_quantity = consumed_quantity + $2,
                 status = CASE WHEN consumed_quantity + $2 = base_quantity
                               THEN 'consumed'::reservation_status ELSE status END,
                 released_at = CASE WHEN consumed_quantity + $2 = base_quantity
                                    THEN now() END,
                 released_by = CASE WHEN consumed_quantity + $2 = base_quantity
                                    THEN $3::uuid END,
                 version = version + 1
             WHERE id = $1
             RETURNING {COLUMNS}"
        )))
        .bind(r.id.as_uuid())
        .bind(take)
        .bind(actor.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(reservation_error)?;
        changed.push(reservation_row(&row)?);
    }
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "inventory.reservation.consumed",
            object_type: source.kind.as_str(),
            object_id: Some(source.id),
            reason: None,
            changes: json!({
                "line": line, "location_id": location, "batch_id": batch,
                "base_quantity": base_quantity,
            }),
        },
    )
    .await?;
    Ok(changed)
}

/// An audit event by the expiry job (a service actor, not a person).
async fn audit_expiry(conn: &mut PgConnection, hold: &ExpiredHold) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO audit_events (id, organization_id, actor_type, actor_label, action,
             object_type, object_id, reason, changes)
         VALUES ($1, $2, 'service', $3, 'inventory.reservation.expired', $4, $5,
                 'the hold ran out', $6)",
    )
    .bind(AuditEventId::new().as_uuid())
    .bind(hold.organization.as_uuid())
    .bind(WORKER_LABEL)
    .bind(&hold.source.kind)
    .bind(hold.source.id)
    .bind(json!({
        "reservations": hold.reservations,
        "released": hold.base_quantity,
    }))
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    Ok(())
}

impl ReservationStore for PgDirectory {
    async fn reserve(
        &self,
        meta: &CommandMeta,
        request: &ReserveRequest,
    ) -> AppResult<Vec<LineReservation>> {
        let user = actor(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, RESERVE_SCOPE).await? {
            return Ok(done);
        }
        let out = reserve_in(&mut tx, meta, user, request).await?;
        complete(&mut tx, meta, RESERVE_SCOPE, &out).await?;
        tx.commit().await.map_err(reservation_error)?;
        Ok(out)
    }

    async fn release(
        &self,
        meta: &CommandMeta,
        source: &ReservationSource,
        line: Option<i32>,
        reason: &str,
    ) -> AppResult<Vec<Reservation>> {
        let user = actor(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, RELEASE_SCOPE).await? {
            return Ok(done);
        }
        let out = release_in(&mut tx, meta, user, source, line, reason).await?;
        complete(&mut tx, meta, RELEASE_SCOPE, &out).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn extend(
        &self,
        meta: &CommandMeta,
        source: &ReservationSource,
        hold: ReservationHold,
    ) -> AppResult<Vec<Reservation>> {
        actor(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, EXTEND_SCOPE).await? {
            return Ok(done);
        }
        let out = extend_in(&mut tx, meta, source, hold).await?;
        complete(&mut tx, meta, EXTEND_SCOPE, &out).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn consume(
        &self,
        meta: &CommandMeta,
        source: &ReservationSource,
        line: i32,
        location: LocationId,
        batch: BatchId,
        base_quantity: i64,
    ) -> AppResult<Vec<Reservation>> {
        let user = actor(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, CONSUME_SCOPE).await? {
            return Ok(done);
        }
        let out = consume_in(
            &mut tx,
            meta,
            user,
            source,
            line,
            location,
            batch,
            base_quantity,
        )
        .await?;
        complete(&mut tx, meta, CONSUME_SCOPE, &out).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn source_reservations(
        &self,
        organization: OrganizationId,
        source: &ReservationSource,
    ) -> AppResult<Vec<Reservation>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM stock_reservations
             WHERE organization_id = $1 AND source_kind = $2 AND source_id = $3
             ORDER BY source_line, created_at, id"
        )))
        .bind(organization.as_uuid())
        .bind(&source.kind)
        .bind(source.id)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(reservation_row)
        .collect()
    }

    async fn availability(
        &self,
        organization: OrganizationId,
        site: BranchId,
        skus: &[SkuId],
    ) -> AppResult<Vec<SkuAvailability>> {
        let ids: Vec<Uuid> = skus.iter().map(|s| s.as_uuid()).collect();
        let rows = sqlx::query(
            "SELECT s.sku_id, s.location_id, s.batch_id, b.expires_on, s.quantity,
                    COALESCE(r.reserved, 0)::bigint AS reserved
             FROM stock_balances s
             JOIN locations l ON l.id = s.location_id
             JOIN batches b ON b.id = s.batch_id
             JOIN branches br ON br.id = s.branch_id
             LEFT JOIN stock_reserved r
                    ON r.organization_id = s.organization_id AND r.location_id = s.location_id
                   AND r.sku_id = s.sku_id AND r.batch_id = s.batch_id
             WHERE s.organization_id = $1 AND s.branch_id = $2 AND s.sku_id = ANY($3)
               AND s.bucket = 'available' AND s.quantity > 0
               AND l.active AND l.location_type NOT IN ('transit', 'dispatch')
               AND b.expires_on > (now() AT TIME ZONE br.timezone)::date
             ORDER BY s.sku_id, b.expires_on, l.code, s.location_id, s.batch_id",
        )
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut out: BTreeMap<SkuId, SkuAvailability> = BTreeMap::new();
        for r in &rows {
            let sku = SkuId::from_uuid(r.try_get("sku_id").map_err(db)?);
            let available: i64 = r.try_get("quantity").map_err(db)?;
            let reserved: i64 = r.try_get("reserved").map_err(db)?;
            let entry = out.entry(sku).or_insert_with(|| SkuAvailability {
                sku_id: sku,
                available: 0,
                reserved: 0,
                available_to_promise: 0,
                batches: Vec::new(),
            });
            let atp = (available - reserved).max(0);
            entry.available += available;
            entry.reserved += reserved;
            entry.available_to_promise += atp;
            entry.batches.push(BatchAvailability {
                location_id: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
                batch_id: BatchId::from_uuid(r.try_get("batch_id").map_err(db)?),
                expires_on: r.try_get("expires_on").map_err(db)?,
                available,
                reserved,
                available_to_promise: atp,
            });
        }
        Ok(out.into_values().collect())
    }

    async fn expire_due(&self) -> AppResult<Vec<ExpiredHold>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        // A concurrent extension holds the row: this waits for it and re-checks the hold.
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE stock_reservations
             SET status = 'expired', released_at = now(), release_reason = 'the hold ran out',
                 version = version + 1
             WHERE status = 'active' AND expires_at IS NOT NULL AND expires_at <= now()
             RETURNING organization_id, {COLUMNS}"
        )))
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        let mut holds: BTreeMap<(Uuid, ReservationSource), ExpiredHold> = BTreeMap::new();
        for row in &rows {
            let org: Uuid = row.try_get("organization_id").map_err(db)?;
            let r = reservation_row(row)?;
            let hold = holds
                .entry((org, r.source.clone()))
                .or_insert_with(|| ExpiredHold {
                    organization: OrganizationId::from_uuid(org),
                    source: r.source.clone(),
                    reservations: Vec::new(),
                    base_quantity: 0,
                });
            hold.reservations.push(r.id);
            hold.base_quantity += r.base_quantity - r.consumed_quantity;
        }
        let holds: Vec<ExpiredHold> = holds.into_values().collect();
        for hold in &holds {
            audit_expiry(&mut tx, hold).await?;
        }
        // Finance F3 (4.2.11): an order awaiting approval keeps its balance holds only as long
        // as its stock hold.
        let orders: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT h.order_id FROM customer_balance_holds h
             JOIN sales_orders o ON o.id = h.order_id
             WHERE h.status IN ('awaiting_approval', 'held') AND o.status = 'awaiting_approval'
               AND o.hold_expires_at <= now()",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        for order in orders {
            sqlx::query(
                "WITH gone AS (
                     UPDATE customer_balance_holds
                     SET released_amount = amount - applied_amount,
                         status = CASE WHEN applied_amount > 0
                                       THEN 'applied'::customer_balance_hold_status
                                       ELSE 'released'::customer_balance_hold_status END,
                         released_at = now(),
                         release_reason = 'the order''s 4-hour hold ran out',
                         version = version + 1
                     WHERE order_id = $1 AND status IN ('awaiting_approval', 'held')
                     RETURNING id, organization_id)
                 INSERT INTO audit_events (id, organization_id, actor_type, actor_label, action,
                     object_type, object_id, reason, changes)
                 SELECT gen_random_uuid(), organization_id, 'service', $2,
                        'customers.balance_hold.released', 'customer_balance_hold', id,
                        'the order''s 4-hour hold ran out', jsonb_build_object('order_id', $1::uuid)
                 FROM gone",
            )
            .bind(order)
            .bind(WORKER_LABEL)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        tx.commit().await.map_err(db)?;
        Ok(holds)
    }
}
