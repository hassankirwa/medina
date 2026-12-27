//! Packing, delivery runs, dispatch, proof of delivery and counter hand-over (plan
//! `sales-delivery` phase 2, ADR 0016).
//!
//! `sales_order_stock` says, per order line, batch and the store location it was picked from,
//! how many base units are staged, packed, in transit and delivered; the line's columns hold
//! the same in sale units. Locks: a run first, then its orders in id order, then each SKU's
//! stock in SKU order (ADR 0015), then balance rows through the posting.

use std::collections::{BTreeMap, BTreeSet};

use medina_application::context::CommandMeta;
use medina_application::ports::delivery::{
    Board, BoardRoute, DeliveryRun, DeliveryStore, OutcomeInput, PackInput, PackRecord, ReadyOrder,
    RunFilter, RunInput, RunStop, RunSummary, StageBatch, StageCounts, StopLine, StopRef,
    ToPickOrder, WarehouseLine, WarehouseOrder,
};
use medina_application::ports::reservations::ReservationSource;
use medina_application::{AppError, AppResult};
use medina_domain::inventory::{PostingKind, StockBucket};
use medina_domain::sales::delivery::{
    RunStatus, StopKind, StopStatus, stop_outcome, take_in_order,
};
use medina_domain::sales::orders::{Fulfilment, OrderStatus};
use medina_domain::shared::ids::{
    BatchId, BranchId, DeliveryRunId, LocationId, OrganizationId, SalesOrderId, SkuId, TransferId,
    UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::fulfilment::{dispatch_location, held};
use super::inventory::commit_ledger;
use super::reservations::{consume_in, lock_stock};
use super::support::{AuditEntry, Claim, audit_meta, check_version, claim, complete, db};
use super::transfers::{post, transit_location};

/// `DR-00042`.
pub(crate) fn run_code(number: i32) -> String {
    format!("DR-{number:05}")
}

fn order_code(number: i32) -> String {
    format!("SO-{number:05}")
}

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor.user_id().ok_or_else(|| {
        AppError::Forbidden("warehouse work is recorded by a signed-in person".into())
    })
}

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse::<T>().map_err(AppError::internal)
}

/// Sets an order's status from its lines after a fulfilment step (`sales_order_progress`),
/// and bumps its version. An order left with nothing delivered and nothing open is cancelled
/// with `reason`.
pub(crate) async fn set_progress(
    conn: &mut PgConnection,
    order: SalesOrderId,
    user: UserId,
    reason: &str,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE sales_orders o
         SET status = p.s,
             cancelled_by = CASE WHEN p.s = 'cancelled' THEN $2 ELSE o.cancelled_by END,
             cancelled_at = CASE WHEN p.s = 'cancelled' THEN now() ELSE o.cancelled_at END,
             cancel_reason = CASE WHEN p.s = 'cancelled' THEN COALESCE(o.cancel_reason, $3)
                                  ELSE o.cancel_reason END,
             updated_by = $2, updated_at = now(), version = o.version + 1
         FROM (SELECT sales_order_progress($1) AS s) p
         WHERE o.id = $1 AND o.status NOT IN ('draft', 'awaiting_approval', 'cancelled')",
    )
    .bind(order.as_uuid())
    .bind(user.as_uuid())
    .bind(reason)
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    Ok(())
}

async fn base_units(
    conn: &mut PgConnection,
    org: OrganizationId,
    skus: &BTreeSet<SkuId>,
) -> AppResult<BTreeMap<SkuId, String>> {
    let ids: Vec<Uuid> = skus.iter().map(|s| s.as_uuid()).collect();
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, base_unit FROM skus WHERE organization_id = $1 AND id = ANY($2)",
    )
    .bind(org.as_uuid())
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .map(|(id, unit)| (SkuId::from_uuid(id), unit))
        .collect())
}

async fn lock_skus(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
    skus: &BTreeSet<SkuId>,
) -> AppResult<()> {
    for sku in skus {
        lock_stock(conn, org, site, *sku).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Warehouse orders
// ---------------------------------------------------------------------------------------

async fn load_order(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesOrderId,
    lock: bool,
) -> AppResult<Option<WarehouseOrder>> {
    let sql = format!(
        "SELECT o.id, o.number, o.site_id, b.code AS site_code, b.name AS site_name,
                g.name AS organization_name, o.customer_id,
                COALESCE(o.customer_code, c.code) AS customer_code,
                COALESCE(o.customer_name, c.name) AS customer_name,
                c.document_style::text AS document_style, o.fulfilment::text AS fulfilment,
                o.status::text AS status, o.version, o.delivery_label, o.delivery_address,
                o.delivery_town, o.delivery_route_id, r.name AS route_name,
                o.requested_delivery_on
         FROM sales_orders o
         JOIN branches b ON b.organization_id = o.organization_id AND b.id = o.site_id
         JOIN organizations g ON g.id = o.organization_id
         JOIN customers c ON c.id = o.customer_id
         LEFT JOIN delivery_routes r
                ON r.organization_id = o.organization_id AND r.id = o.delivery_route_id
         WHERE o.organization_id = $1 AND o.id = $2
           AND o.status NOT IN ('draft', 'awaiting_approval'){}",
        if lock { " FOR UPDATE OF o" } else { "" }
    );
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
    else {
        return Ok(None);
    };
    let batches = sqlx::query(
        "SELECT s.line_no, s.batch_id, bt.lot_number, bt.expires_on, s.location_id,
                loc.code AS location_code, s.staged, s.packed, s.in_transit, s.delivered
         FROM sales_order_stock s
         JOIN batches bt ON bt.id = s.batch_id
         JOIN locations loc ON loc.id = s.location_id
         WHERE s.order_id = $1
           AND s.staged + s.packed + s.in_transit + s.delivered > 0
         ORDER BY s.line_no, bt.expires_on, loc.code, s.batch_id",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut by_line: BTreeMap<i32, Vec<StageBatch>> = BTreeMap::new();
    for b in &batches {
        by_line
            .entry(b.try_get("line_no").map_err(db)?)
            .or_default()
            .push(StageBatch {
                batch_id: BatchId::from_uuid(b.try_get("batch_id").map_err(db)?),
                lot_number: b.try_get("lot_number").map_err(db)?,
                expires_on: b.try_get("expires_on").map_err(db)?,
                location_id: LocationId::from_uuid(b.try_get("location_id").map_err(db)?),
                location_code: b.try_get("location_code").map_err(db)?,
                staged: b.try_get("staged").map_err(db)?,
                packed: b.try_get("packed").map_err(db)?,
                in_transit: b.try_get("in_transit").map_err(db)?,
                delivered: b.try_get("delivered").map_err(db)?,
            });
    }
    let lines = sqlx::query(
        "SELECT line_no, sku_id, unit_code, per_unit, quantity, reserved_quantity,
                backordered_quantity, cancelled_quantity, staged_quantity, packed_quantity,
                in_transit_quantity, delivered_quantity
         FROM sales_order_lines WHERE order_id = $1 ORDER BY line_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|l| {
        let line_no: i32 = l.try_get("line_no").map_err(db)?;
        Ok(WarehouseLine {
            line_no,
            sku_id: SkuId::from_uuid(l.try_get("sku_id").map_err(db)?),
            unit_code: l.try_get("unit_code").map_err(db)?,
            per_unit: l.try_get("per_unit").map_err(db)?,
            quantity: l.try_get("quantity").map_err(db)?,
            reserved: l.try_get("reserved_quantity").map_err(db)?,
            backordered: l.try_get("backordered_quantity").map_err(db)?,
            cancelled: l.try_get("cancelled_quantity").map_err(db)?,
            staged: l.try_get("staged_quantity").map_err(db)?,
            packed: l.try_get("packed_quantity").map_err(db)?,
            in_transit: l.try_get("in_transit_quantity").map_err(db)?,
            delivered: l.try_get("delivered_quantity").map_err(db)?,
            batches: by_line.remove(&line_no).unwrap_or_default(),
        })
    })
    .collect::<AppResult<Vec<_>>>()?;
    let packs = sqlx::query(
        "SELECT outcome::text AS outcome, counts, cartons, note, override_reason, packed_by,
                packed_at
         FROM sales_order_packs WHERE order_id = $1 ORDER BY packed_at, id",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|p| {
        let counts: serde_json::Value = p.try_get("counts").map_err(db)?;
        let counts = counts
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| {
                        Some((
                            i32::try_from(c.get("line_no")?.as_i64()?).ok()?,
                            c.get("quantity")?.as_i64()?,
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(PackRecord {
            outcome: stored(&p.try_get::<String, _>("outcome").map_err(db)?)?,
            counts,
            cartons: p.try_get("cartons").map_err(db)?,
            note: p.try_get("note").map_err(db)?,
            override_reason: p.try_get("override_reason").map_err(db)?,
            packed_by: UserId::from_uuid(p.try_get("packed_by").map_err(db)?),
            packed_at: p.try_get("packed_at").map_err(db)?,
        })
    })
    .collect::<AppResult<Vec<_>>>()?;
    Ok(Some(WarehouseOrder {
        id,
        number: row.try_get("number").map_err(db)?,
        site_id: BranchId::from_uuid(row.try_get("site_id").map_err(db)?),
        site_code: row.try_get("site_code").map_err(db)?,
        site_name: row.try_get("site_name").map_err(db)?,
        organization_name: row.try_get("organization_name").map_err(db)?,
        customer_id: medina_domain::shared::ids::CustomerId::from_uuid(
            row.try_get("customer_id").map_err(db)?,
        ),
        customer_code: row.try_get("customer_code").map_err(db)?,
        customer_name: row.try_get("customer_name").map_err(db)?,
        document_style: stored(&row.try_get::<String, _>("document_style").map_err(db)?)?,
        fulfilment: stored(&row.try_get::<String, _>("fulfilment").map_err(db)?)?,
        status: stored(&row.try_get::<String, _>("status").map_err(db)?)?,
        version: row.try_get("version").map_err(db)?,
        delivery_label: row.try_get("delivery_label").map_err(db)?,
        delivery_address: row.try_get("delivery_address").map_err(db)?,
        delivery_town: row.try_get("delivery_town").map_err(db)?,
        route_id: row.try_get("delivery_route_id").map_err(db)?,
        route_name: row.try_get("route_name").map_err(db)?,
        requested_delivery_on: row.try_get("requested_delivery_on").map_err(db)?,
        lines,
        packs,
    }))
}

async fn locked_order(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesOrderId,
    expected_version: i32,
) -> AppResult<WarehouseOrder> {
    let o = load_order(conn, org, id, true)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    check_version(o.version, expected_version)?;
    if o.status == OrderStatus::Cancelled {
        return Err(AppError::InvalidState(format!(
            "{} is cancelled",
            order_code(o.number)
        )));
    }
    Ok(o)
}

async fn reload_order(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesOrderId,
) -> AppResult<WarehouseOrder> {
    load_order(conn, org, id, false)
        .await?
        .ok_or_else(|| AppError::internal("the order was just written"))
}

async fn pending_pick(conn: &mut PgConnection, order: SalesOrderId) -> AppResult<Option<i32>> {
    sqlx::query_scalar(
        "SELECT p.number FROM pick_list_lines pl JOIN pick_lists p ON p.id = pl.pick_list_id
         WHERE pl.order_id = $1 AND pl.status = 'pending' ORDER BY p.number LIMIT 1",
    )
    .bind(order.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)
}

/// Whether `user` picked any of the order's units since its last packing check (G4).
async fn picked_by(conn: &mut PgConnection, order: SalesOrderId, user: UserId) -> AppResult<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM pick_list_lines pl
             WHERE pl.order_id = $1 AND pl.picked_by = $2 AND pl.picked_quantity > 0
               AND pl.picked_at > COALESCE(
                   (SELECT max(p.packed_at) FROM sales_order_packs p
                    WHERE p.order_id = $1 AND p.outcome = 'packed'), '-infinity'))",
    )
    .bind(order.as_uuid())
    .bind(user.as_uuid())
    .fetch_one(conn)
    .await
    .map_err(db)
}

async fn audit_order(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &str,
    id: SalesOrderId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "sales_order",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

// ---------------------------------------------------------------------------------------
// Delivery runs
// ---------------------------------------------------------------------------------------

async fn load_run(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: DeliveryRunId,
    lock: bool,
) -> AppResult<Option<DeliveryRun>> {
    let sql = format!(
        "SELECT dr.id, dr.number, dr.site_id, dr.route_id, r.name AS route_name, dr.run_date,
                dr.vehicle, dr.driver, dr.note, dr.status::text AS status, dr.created_by,
                dr.created_at, dr.dispatched_by, dr.dispatched_at, dr.completed_at, dr.version
         FROM delivery_runs dr
         LEFT JOIN delivery_routes r ON r.organization_id = dr.organization_id AND r.id = dr.route_id
         WHERE dr.organization_id = $1 AND dr.id = $2{}",
        if lock { " FOR UPDATE OF dr" } else { "" }
    );
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
    else {
        return Ok(None);
    };
    let stops = sqlx::query(
        "SELECT s.stop_no, s.kind::text AS kind, s.order_id, o.number AS order_number,
                s.transfer_id, t.number AS transfer_number,
                COALESCE(o.customer_name, c.name, tb.name) AS party,
                o.delivery_address, o.delivery_town, s.status::text AS status,
                s.failure_reason::text AS failure_reason, s.reason, s.received_by,
                s.delivered_on, s.lines, s.recorded_by, s.recorded_at,
                s.scan IS NOT NULL AS has_scan
         FROM delivery_run_stops s
         LEFT JOIN sales_orders o ON o.id = s.order_id
         LEFT JOIN customers c ON c.id = o.customer_id
         LEFT JOIN transfers t ON t.id = s.transfer_id
         LEFT JOIN branches tb ON tb.organization_id = t.organization_id AND tb.id = t.to_branch_id
         WHERE s.run_id = $1 ORDER BY s.stop_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(stop_row)
    .collect::<AppResult<Vec<_>>>()?;
    Ok(Some(DeliveryRun {
        id,
        number: row.try_get("number").map_err(db)?,
        site_id: BranchId::from_uuid(row.try_get("site_id").map_err(db)?),
        route_id: row.try_get("route_id").map_err(db)?,
        route_name: row.try_get("route_name").map_err(db)?,
        run_date: row.try_get("run_date").map_err(db)?,
        vehicle: row.try_get("vehicle").map_err(db)?,
        driver: row.try_get("driver").map_err(db)?,
        note: row.try_get("note").map_err(db)?,
        status: stored(&row.try_get::<String, _>("status").map_err(db)?)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        dispatched_by: row
            .try_get::<Option<Uuid>, _>("dispatched_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        dispatched_at: row.try_get("dispatched_at").map_err(db)?,
        completed_at: row.try_get("completed_at").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
        stops,
    }))
}

fn stop_row(r: &PgRow) -> AppResult<RunStop> {
    let lines: serde_json::Value = r.try_get("lines").map_err(db)?;
    let failure: Option<String> = r.try_get("failure_reason").map_err(db)?;
    Ok(RunStop {
        stop_no: r.try_get("stop_no").map_err(db)?,
        kind: stored(&r.try_get::<String, _>("kind").map_err(db)?)?,
        order_id: r
            .try_get::<Option<Uuid>, _>("order_id")
            .map_err(db)?
            .map(SalesOrderId::from_uuid),
        order_number: r.try_get("order_number").map_err(db)?,
        transfer_id: r
            .try_get::<Option<Uuid>, _>("transfer_id")
            .map_err(db)?
            .map(TransferId::from_uuid),
        transfer_number: r.try_get("transfer_number").map_err(db)?,
        party: r
            .try_get::<Option<String>, _>("party")
            .map_err(db)?
            .unwrap_or_default(),
        delivery_address: r.try_get("delivery_address").map_err(db)?,
        delivery_town: r.try_get("delivery_town").map_err(db)?,
        status: stored(&r.try_get::<String, _>("status").map_err(db)?)?,
        failure_reason: failure.as_deref().map(stored).transpose()?,
        reason: r.try_get("reason").map_err(db)?,
        received_by: r.try_get("received_by").map_err(db)?,
        delivered_on: r.try_get("delivered_on").map_err(db)?,
        lines: serde_json::from_value(lines).map_err(AppError::internal)?,
        recorded_by: r
            .try_get::<Option<Uuid>, _>("recorded_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        recorded_at: r.try_get("recorded_at").map_err(db)?,
        has_scan: r.try_get("has_scan").map_err(db)?,
    })
}

async fn reload_run(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: DeliveryRunId,
) -> AppResult<DeliveryRun> {
    load_run(conn, org, id, false)
        .await?
        .ok_or_else(|| AppError::internal("the run was just written"))
}

async fn locked_run(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: DeliveryRunId,
    expected_version: i32,
) -> AppResult<DeliveryRun> {
    let run = load_run(conn, org, id, true)
        .await?
        .ok_or(AppError::NotFound("delivery run"))?;
    check_version(run.version, expected_version)?;
    Ok(run)
}

/// Checks a run's route and stops: packed delivery orders and dispatched transfers of the
/// site, none waiting on another run.
async fn check_stops(
    conn: &mut PgConnection,
    org: OrganizationId,
    input: &RunInput,
    run: Option<DeliveryRunId>,
) -> AppResult<()> {
    if let Some(route) = input.route_id {
        let branch: Option<Uuid> = sqlx::query_scalar(
            "SELECT branch_id FROM delivery_routes WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(route)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
        if branch != Some(input.site.as_uuid()) {
            return Err(AppError::field("route_id", "not a route of the run's site"));
        }
    }
    let other = run.map(|r| r.as_uuid());
    for (i, stop) in input.stops.iter().enumerate() {
        match stop {
            StopRef::Order(id) => {
                let row = sqlx::query(
                    "SELECT o.number, o.site_id, o.fulfilment::text AS fulfilment,
                            o.status::text AS status,
                            (SELECT COALESCE(sum(l.packed_quantity), 0)::bigint
                             FROM sales_order_lines l WHERE l.order_id = o.id) AS packed,
                            (SELECT dr.number FROM delivery_run_stops s
                             JOIN delivery_runs dr ON dr.id = s.run_id
                             WHERE s.order_id = o.id AND s.status = 'pending'
                               AND ($3::uuid IS NULL OR s.run_id <> $3) LIMIT 1) AS other_run
                     FROM sales_orders o WHERE o.organization_id = $1 AND o.id = $2",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(other)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db)?
                .ok_or(AppError::NotFound("sales order"))?;
                let number: i32 = row.try_get("number").map_err(db)?;
                let site: Uuid = row.try_get("site_id").map_err(db)?;
                let fulfilment: Fulfilment =
                    stored(&row.try_get::<String, _>("fulfilment").map_err(db)?)?;
                let packed: i64 = row.try_get("packed").map_err(db)?;
                let other_run: Option<i32> = row.try_get("other_run").map_err(db)?;
                if site != input.site.as_uuid() {
                    return Err(AppError::field(
                        format!("stops[{i}]"),
                        format!("{} sells from another site", order_code(number)),
                    ));
                }
                if fulfilment == Fulfilment::Collect {
                    return Err(AppError::field(
                        format!("stops[{i}]"),
                        format!("{} is collected at the counter", order_code(number)),
                    ));
                }
                if packed == 0 {
                    return Err(AppError::InvalidState(format!(
                        "{} has nothing packed to send",
                        order_code(number)
                    )));
                }
                if let Some(n) = other_run {
                    return Err(AppError::InvalidState(format!(
                        "{} is already on {}",
                        order_code(number),
                        run_code(n)
                    )));
                }
            }
            StopRef::Transfer(id) => {
                let row = sqlx::query(
                    "SELECT t.number, t.from_branch_id, t.status::text AS status,
                            (SELECT dr.number FROM delivery_run_stops s
                             JOIN delivery_runs dr ON dr.id = s.run_id
                             WHERE s.transfer_id = t.id AND s.status = 'pending'
                               AND ($3::uuid IS NULL OR s.run_id <> $3) LIMIT 1) AS other_run
                     FROM transfers t WHERE t.organization_id = $1 AND t.id = $2",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(other)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db)?
                .ok_or(AppError::NotFound("transfer"))?;
                let number: i32 = row.try_get("number").map_err(db)?;
                let from: Uuid = row.try_get("from_branch_id").map_err(db)?;
                let status: String = row.try_get("status").map_err(db)?;
                let other_run: Option<i32> = row.try_get("other_run").map_err(db)?;
                if from != input.site.as_uuid() {
                    return Err(AppError::field(
                        format!("stops[{i}]"),
                        format!("TR-{number:05} leaves from another site"),
                    ));
                }
                if status != "dispatched" {
                    return Err(AppError::InvalidState(format!(
                        "TR-{number:05} is {status}; dispatch the transfer first (G6)"
                    )));
                }
                if let Some(n) = other_run {
                    return Err(AppError::InvalidState(format!(
                        "TR-{number:05} is already on {}",
                        run_code(n)
                    )));
                }
            }
        }
    }
    Ok(())
}

async fn insert_stops(
    conn: &mut PgConnection,
    org: OrganizationId,
    run: DeliveryRunId,
    stops: &[StopRef],
) -> AppResult<()> {
    for (i, stop) in stops.iter().enumerate() {
        let (kind, order, transfer) = match stop {
            StopRef::Order(o) => ("order", Some(o.as_uuid()), None),
            StopRef::Transfer(t) => ("transfer", None, Some(t.as_uuid())),
        };
        sqlx::query(
            "INSERT INTO delivery_run_stops
                 (id, organization_id, run_id, stop_no, kind, order_id, transfer_id)
             VALUES ($1, $2, $3, $4, $5::delivery_stop_kind, $6, $7)",
        )
        .bind(Uuid::now_v7())
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .bind(i32::try_from(i + 1).map_err(AppError::internal)?)
        .bind(kind)
        .bind(order)
        .bind(transfer)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

async fn audit_run(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &str,
    id: DeliveryRunId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "delivery_run",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

fn stops_json(stops: &[StopRef]) -> serde_json::Value {
    json!(
        stops
            .iter()
            .map(|s| match s {
                StopRef::Order(o) => json!({"order_id": o}),
                StopRef::Transfer(t) => json!({"transfer_id": t}),
            })
            .collect::<Vec<_>>()
    )
}

/// One row of an order's stock on the road, with what the posting needs.
struct RoadRow {
    line_no: i32,
    sku: SkuId,
    batch: BatchId,
    location: LocationId,
    base: i64,
    expired: bool,
}

impl DeliveryStore for PgDirectory {
    async fn warehouse_order(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
    ) -> AppResult<Option<WarehouseOrder>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_order(&mut conn, organization, id, false).await
    }

    async fn pack(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        input: &PackInput,
    ) -> AppResult<WarehouseOrder> {
        const SCOPE: &str = "sales.warehouse.pack";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        let o = locked_order(&mut tx, org, id, input.expected_version).await?;
        if let Some(list) = pending_pick(&mut tx, id).await? {
            return Err(AppError::InvalidState(format!(
                "{} is still on {}: record the picks first",
                order_code(o.number),
                super::fulfilment::pick_list_code(list)
            )));
        }
        if o.lines.iter().all(|l| l.staged == 0) {
            return Err(AppError::InvalidState(format!(
                "{} has nothing picked waiting for the check",
                order_code(o.number)
            )));
        }
        let mut counted = BTreeSet::new();
        for (i, (line_no, quantity)) in input.counts.iter().enumerate() {
            let Some(line) = o
                .lines
                .iter()
                .find(|l| l.line_no == *line_no && l.staged > 0)
            else {
                return Err(AppError::field(
                    format!("lines[{i}].line_no"),
                    "has nothing picked to check",
                ));
            };
            if !counted.insert(*line_no) {
                return Err(AppError::field(format!("lines[{i}]"), "each line once"));
            }
            if *quantity != line.staged {
                return Err(AppError::field(
                    format!("lines[{i}].quantity"),
                    format!(
                        "counted {quantity}, picked {}: send it back to the picker",
                        line.staged
                    ),
                ));
            }
        }
        if let Some(missed) = o
            .lines
            .iter()
            .find(|l| l.staged > 0 && !counted.contains(&l.line_no))
        {
            return Err(AppError::field(
                "lines",
                format!("count line {} too", missed.line_no),
            ));
        }
        if input.override_reason.is_none() && picked_by(&mut tx, id, user).await? {
            return Err(AppError::Forbidden(
                "packing is checked by someone other than the picker (G4)".into(),
            ));
        }
        sqlx::query(
            "INSERT INTO sales_order_packs
                 (id, organization_id, order_id, outcome, counts, cartons, note, override_reason,
                  packed_by)
             VALUES ($1, $2, $3, 'packed', $4, $5, $6, $7, $8)",
        )
        .bind(Uuid::now_v7())
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(json!(
            input
                .counts
                .iter()
                .map(|(l, q)| json!({"line_no": l, "quantity": q}))
                .collect::<Vec<_>>()
        ))
        .bind(input.cartons)
        .bind(&input.note)
        .bind(&input.override_reason)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "UPDATE sales_order_stock SET packed = packed + staged, staged = 0
             WHERE order_id = $1 AND staged > 0",
        )
        .bind(id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "UPDATE sales_order_lines
             SET packed_quantity = packed_quantity + staged_quantity, staged_quantity = 0
             WHERE order_id = $1 AND staged_quantity > 0",
        )
        .bind(id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        set_progress(&mut tx, id, user, "Packed").await?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.packed",
            id,
            input.override_reason.as_deref(),
            json!({
                "counts": input.counts, "cartons": input.cartons, "note": input.note,
                "override_reason": input.override_reason,
            }),
        )
        .await?;
        let after = reload_order(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn send_back(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<WarehouseOrder> {
        const SCOPE: &str = "sales.warehouse.send_back";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        let o = locked_order(&mut tx, org, id, expected_version).await?;
        if o.lines.iter().all(|l| l.staged == 0) {
            return Err(AppError::InvalidState(format!(
                "{} has nothing picked waiting for the check",
                order_code(o.number)
            )));
        }
        sqlx::query(
            "INSERT INTO sales_order_packs (id, organization_id, order_id, outcome, note, packed_by)
             VALUES ($1, $2, $3, 'sent_back', $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(reason)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "UPDATE sales_orders SET updated_by = $2, updated_at = now(), version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.pack_sent_back",
            id,
            Some(reason),
            json!({}),
        )
        .await?;
        let after = reload_order(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn hand_over(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
    ) -> AppResult<WarehouseOrder> {
        const SCOPE: &str = "sales.warehouse.hand_over";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        let o = locked_order(&mut tx, org, id, expected_version).await?;
        if o.fulfilment != Fulfilment::Collect {
            return Err(AppError::InvalidState(format!(
                "{} is delivered on a run; only collect orders are handed over at the counter",
                order_code(o.number)
            )));
        }
        if let Some(list) = pending_pick(&mut tx, id).await? {
            return Err(AppError::InvalidState(format!(
                "{} is on {} in the warehouse",
                order_code(o.number),
                super::fulfilment::pick_list_code(list)
            )));
        }
        if o.lines.iter().any(|l| l.staged > 0) {
            return Err(AppError::InvalidState(format!(
                "{} was picked but not yet checked; pack it first, then hand it over",
                order_code(o.number)
            )));
        }
        if o.lines.iter().any(|l| l.in_transit > 0) {
            return Err(AppError::InvalidState(format!(
                "{} has units on the road",
                order_code(o.number)
            )));
        }
        // A customer on cash terms has paid, or the head of branch let it go early (F4).
        super::payment_on_delivery::require_paid_for_hand_over(&mut tx, org, id).await?;
        let lines: Vec<&WarehouseLine> = o.lines.iter().filter(|l| l.reserved > 0).collect();
        // Units the warehouse already picked and checked: they leave staging → transit → out.
        let packed: Vec<(i32, Uuid, Uuid, Uuid, i64)> = sqlx::query_as(
            "SELECT s.line_no, l.sku_id, s.batch_id, s.location_id, s.packed
             FROM sales_order_stock s
             JOIN sales_order_lines l ON l.order_id = s.order_id AND l.line_no = s.line_no
             WHERE s.order_id = $1 AND s.packed > 0",
        )
        .bind(id.as_uuid())
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        if lines.is_empty() && packed.is_empty() {
            return Err(AppError::InvalidState(format!(
                "{} has no stock held to hand over",
                order_code(o.number)
            )));
        }
        let mut skus: BTreeSet<SkuId> = lines.iter().map(|l| l.sku_id).collect();
        skus.extend(packed.iter().map(|r| SkuId::from_uuid(r.1)));
        lock_skus(&mut tx, org, o.site_id, &skus).await?;
        let source = ReservationSource {
            kind: "sales_order".into(),
            id: id.as_uuid(),
        };
        let mut entries: BTreeMap<(LocationId, SkuId, BatchId, StockBucket), i64> = BTreeMap::new();
        let mut taken: Vec<(i32, LocationId, BatchId, i64)> = Vec::new();
        for l in &lines {
            let holding = held(&mut tx, org, id, l.line_no).await?;
            let base: i64 = holding.iter().map(|h| h.base_quantity).sum();
            if base != l.reserved * l.per_unit {
                return Err(AppError::InvalidState(format!(
                    "line {} of {} no longer holds its {} units",
                    l.line_no,
                    order_code(o.number),
                    l.reserved
                )));
            }
            for h in holding {
                consume_in(
                    &mut tx,
                    meta,
                    user,
                    &source,
                    l.line_no,
                    h.location_id,
                    h.batch_id,
                    h.base_quantity,
                )
                .await?;
                *entries
                    .entry((h.location_id, l.sku_id, h.batch_id, StockBucket::Available))
                    .or_default() -= h.base_quantity;
                taken.push((l.line_no, h.location_id, h.batch_id, h.base_quantity));
            }
        }
        let units = base_units(&mut tx, org, &skus).await?;
        // Picked and issued in one step, through the ledger's own path: shelf → staging →
        // transit → out (each posting its own source), all in base units.
        let staging = dispatch_location(&mut tx, org, o.site_id).await?;
        let transit = transit_location(&mut tx, org, o.site_id).await?;
        let mut to_staging = entries.clone();
        let mut to_transit = BTreeMap::new();
        let mut out = BTreeMap::new();
        for (_, sku, batch, _, n) in &packed {
            let (sku, batch) = (SkuId::from_uuid(*sku), BatchId::from_uuid(*batch));
            *to_transit
                .entry((staging, sku, batch, StockBucket::Available))
                .or_default() -= n;
            *to_transit
                .entry((transit, sku, batch, StockBucket::Available))
                .or_default() += n;
            *out.entry((transit, sku, batch, StockBucket::Available))
                .or_default() -= n;
        }
        for ((_, sku, batch, _), n) in &entries {
            *to_staging
                .entry((staging, *sku, *batch, StockBucket::Available))
                .or_default() -= n;
            *to_transit
                .entry((staging, *sku, *batch, StockBucket::Available))
                .or_default() += n;
            *to_transit
                .entry((transit, *sku, *batch, StockBucket::Available))
                .or_default() -= n;
            *out.entry((transit, *sku, *batch, StockBucket::Available))
                .or_default() += n;
        }
        let hand_over = Uuid::now_v7();
        let mut posting_ids = Vec::new();
        to_staging.retain(|_, n| *n != 0);
        to_transit.retain(|_, n| *n != 0);
        out.retain(|_, n| *n != 0);
        for (kind, source, lines) in [
            (PostingKind::SalesPick, "hand_over_pick", &to_staging),
            (
                PostingKind::SalesDispatch,
                "hand_over_dispatch",
                &to_transit,
            ),
            (PostingKind::SalesDelivery, "hand_over_issue", &out),
        ] {
            if lines.is_empty() {
                continue;
            }
            let posted = post(
                &mut tx,
                meta,
                user,
                o.site_id,
                kind,
                (source, hand_over),
                None,
                lines,
                &units,
            )
            .await?;
            posting_ids.push(posted.id);
        }
        for (line_no, location, batch, base) in &taken {
            sqlx::query(
                "INSERT INTO sales_order_stock
                     (organization_id, order_id, line_no, batch_id, location_id, delivered)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (order_id, line_no, batch_id, location_id)
                 DO UPDATE SET delivered = sales_order_stock.delivered + EXCLUDED.delivered",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(line_no)
            .bind(batch.as_uuid())
            .bind(location.as_uuid())
            .bind(base)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        sqlx::query(
            "UPDATE sales_order_stock SET delivered = delivered + packed, packed = 0
             WHERE order_id = $1 AND packed > 0",
        )
        .bind(id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let mut handed: BTreeMap<i32, i64> =
            lines.iter().map(|l| (l.line_no, l.reserved)).collect();
        for l in o.lines.iter().filter(|l| l.packed > 0) {
            *handed.entry(l.line_no).or_default() += l.packed;
        }
        for (line_no, quantity) in &handed {
            sqlx::query(
                "INSERT INTO sales_deliveries
                     (id, organization_id, order_id, line_no, quantity, delivered_on, recorded_by)
                 SELECT $1, $2, $3, $4, $5, (now() AT TIME ZONE b.timezone)::date, $6
                 FROM branches b WHERE b.organization_id = $2 AND b.id = $7",
            )
            .bind(Uuid::now_v7())
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(line_no)
            .bind(quantity)
            .bind(user.as_uuid())
            .bind(o.site_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        sqlx::query(
            "UPDATE sales_order_lines
             SET picked_quantity = picked_quantity + reserved_quantity,
                 delivered_quantity = delivered_quantity + reserved_quantity + packed_quantity,
                 reserved_quantity = 0, packed_quantity = 0
             WHERE order_id = $1 AND reserved_quantity + packed_quantity > 0",
        )
        .bind(id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        set_progress(&mut tx, id, user, "Handed over").await?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.handed_over",
            id,
            None,
            json!({
                "postings": posting_ids,
                "lines": handed.iter().map(|(n, q)| json!({"line_no": n, "quantity": q}))
                    .collect::<Vec<_>>(),
            }),
        )
        .await?;
        let after = reload_order(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        commit_ledger(tx).await?;
        Ok(after)
    }

    async fn board(
        &self,
        organization: OrganizationId,
        site: BranchId,
        requested_on: Option<Date>,
    ) -> AppResult<Board> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(
            "WITH o AS (
                 SELECT o.id, o.delivery_route_id AS route_id, r.name AS route_name,
                        EXISTS (SELECT 1 FROM sales_order_lines l
                                WHERE l.order_id = o.id AND l.reserved_quantity > 0
                                  AND NOT EXISTS (
                                      SELECT 1 FROM pick_list_lines pl
                                      WHERE pl.order_id = o.id AND pl.order_line_no = l.line_no
                                        AND pl.status = 'pending')) AS to_pick,
                        EXISTS (SELECT 1 FROM pick_list_lines pl
                                WHERE pl.order_id = o.id AND pl.status = 'pending') AS picking,
                        EXISTS (SELECT 1 FROM sales_order_lines l
                                WHERE l.order_id = o.id AND l.staged_quantity > 0) AS to_pack,
                        COALESCE((SELECT p.outcome = 'sent_back' FROM sales_order_packs p
                                  WHERE p.order_id = o.id
                                  ORDER BY p.packed_at DESC, p.id DESC LIMIT 1), false)
                            AS sent_back,
                        EXISTS (SELECT 1 FROM sales_order_lines l
                                WHERE l.order_id = o.id AND l.packed_quantity > 0) AS ready,
                        EXISTS (SELECT 1 FROM sales_order_lines l
                                WHERE l.order_id = o.id AND l.in_transit_quantity > 0) AS on_road
                 FROM sales_orders o
                 LEFT JOIN delivery_routes r
                        ON r.organization_id = o.organization_id AND r.id = o.delivery_route_id
                 WHERE o.organization_id = $1 AND o.site_id = $2
                   AND o.status IN ('confirmed', 'picking', 'packed', 'dispatched',
                                    'partly_delivered')
                   AND ($3::date IS NULL OR o.requested_delivery_on = $3))
             SELECT route_id, route_name,
                    count(*) FILTER (WHERE to_pick) AS to_pick,
                    count(*) FILTER (WHERE picking) AS picking,
                    count(*) FILTER (WHERE to_pack) AS to_pack,
                    count(*) FILTER (WHERE to_pack AND sent_back) AS sent_back,
                    count(*) FILTER (WHERE ready) AS ready,
                    count(*) FILTER (WHERE on_road) AS on_road
             FROM o GROUP BY route_id, route_name ORDER BY route_name NULLS LAST",
        )
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .bind(requested_on)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut total = StageCounts::default();
        let mut routes = Vec::new();
        for r in &rows {
            let counts = StageCounts {
                to_pick: r.try_get("to_pick").map_err(db)?,
                picking: r.try_get("picking").map_err(db)?,
                to_pack: r.try_get("to_pack").map_err(db)?,
                sent_back: r.try_get("sent_back").map_err(db)?,
                ready: r.try_get("ready").map_err(db)?,
                on_the_road: r.try_get("on_road").map_err(db)?,
            };
            total.to_pick += counts.to_pick;
            total.picking += counts.picking;
            total.to_pack += counts.to_pack;
            total.sent_back += counts.sent_back;
            total.ready += counts.ready;
            total.on_the_road += counts.on_the_road;
            routes.push(BoardRoute {
                route_id: r.try_get("route_id").map_err(db)?,
                route_name: r.try_get("route_name").map_err(db)?,
                counts,
            });
        }
        let delivered_today: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT d.order_id) FROM sales_deliveries d
             JOIN sales_orders o ON o.id = d.order_id
             JOIN branches b ON b.organization_id = o.organization_id AND b.id = o.site_id
             WHERE o.organization_id = $1 AND o.site_id = $2
               AND d.delivered_on = (now() AT TIME ZONE b.timezone)::date",
        )
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
        let runs_on_the_road: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM delivery_runs
             WHERE organization_id = $1 AND site_id = $2 AND status = 'dispatched'",
        )
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
        Ok(Board {
            site_id: site,
            counts: total,
            delivered_today,
            runs_on_the_road,
            routes,
        })
    }

    async fn ready(
        &self,
        organization: OrganizationId,
        site: BranchId,
    ) -> AppResult<Vec<ReadyOrder>> {
        sqlx::query(
            "SELECT o.id, o.number, COALESCE(o.customer_name, c.name) AS customer_name,
                    o.fulfilment::text AS fulfilment, o.delivery_town, o.delivery_route_id,
                    r.name AS route_name, o.requested_delivery_on,
                    (SELECT p.cartons FROM sales_order_packs p
                     WHERE p.order_id = o.id AND p.outcome = 'packed'
                     ORDER BY p.packed_at DESC, p.id DESC LIMIT 1) AS cartons,
                    (SELECT max(p.packed_at) FROM sales_order_packs p
                     WHERE p.order_id = o.id AND p.outcome = 'packed') AS packed_at,
                    (SELECT dr.number FROM delivery_run_stops s
                     JOIN delivery_runs dr ON dr.id = s.run_id
                     WHERE s.order_id = o.id AND s.status = 'pending' LIMIT 1) AS run_number,
                    o.version
             FROM sales_orders o
             JOIN customers c ON c.id = o.customer_id
             LEFT JOIN delivery_routes r
                    ON r.organization_id = o.organization_id AND r.id = o.delivery_route_id
             WHERE o.organization_id = $1 AND o.site_id = $2
               AND o.status NOT IN ('draft', 'awaiting_approval', 'cancelled')
               AND EXISTS (SELECT 1 FROM sales_order_lines l
                           WHERE l.order_id = o.id AND l.packed_quantity > 0)
             ORDER BY packed_at NULLS LAST, o.number LIMIT 500",
        )
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(ReadyOrder {
                order_id: SalesOrderId::from_uuid(r.try_get("id").map_err(db)?),
                number: r.try_get("number").map_err(db)?,
                customer_name: r.try_get("customer_name").map_err(db)?,
                fulfilment: stored(&r.try_get::<String, _>("fulfilment").map_err(db)?)?,
                delivery_town: r.try_get("delivery_town").map_err(db)?,
                route_id: r.try_get("delivery_route_id").map_err(db)?,
                route_name: r.try_get("route_name").map_err(db)?,
                requested_delivery_on: r.try_get("requested_delivery_on").map_err(db)?,
                cartons: r.try_get("cartons").map_err(db)?,
                packed_at: r.try_get("packed_at").map_err(db)?,
                run_number: r.try_get("run_number").map_err(db)?,
                version: r.try_get("version").map_err(db)?,
            })
        })
        .collect()
    }

    async fn to_pick(
        &self,
        organization: OrganizationId,
        site: BranchId,
    ) -> AppResult<Vec<ToPickOrder>> {
        sqlx::query(
            "SELECT o.id, o.number, COALESCE(o.customer_name, c.name) AS customer_name,
                    o.fulfilment::text AS fulfilment, o.delivery_town, o.delivery_route_id,
                    r.name AS route_name, o.requested_delivery_on,
                    COALESCE(o.approved_at, o.confirmed_at) AS confirmed_at,
                    (SELECT count(*) FROM sales_order_lines l
                     WHERE l.order_id = o.id AND l.reserved_quantity > 0
                       AND NOT EXISTS (
                           SELECT 1 FROM pick_list_lines pl
                           WHERE pl.order_id = o.id AND pl.order_line_no = l.line_no
                             AND pl.status = 'pending')) AS line_count
             FROM sales_orders o
             JOIN customers c ON c.id = o.customer_id
             LEFT JOIN delivery_routes r
                    ON r.organization_id = o.organization_id AND r.id = o.delivery_route_id
             WHERE o.organization_id = $1 AND o.site_id = $2
               AND o.status IN ('confirmed', 'picking', 'packed', 'dispatched', 'partly_delivered')
               AND EXISTS (SELECT 1 FROM sales_order_lines l
                           WHERE l.order_id = o.id AND l.reserved_quantity > 0
                             AND NOT EXISTS (
                                 SELECT 1 FROM pick_list_lines pl
                                 WHERE pl.order_id = o.id AND pl.order_line_no = l.line_no
                                   AND pl.status = 'pending'))
             ORDER BY o.requested_delivery_on NULLS LAST, confirmed_at NULLS LAST, o.number
             LIMIT 500",
        )
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(ToPickOrder {
                order_id: SalesOrderId::from_uuid(r.try_get("id").map_err(db)?),
                number: r.try_get("number").map_err(db)?,
                customer_name: r.try_get("customer_name").map_err(db)?,
                fulfilment: stored(&r.try_get::<String, _>("fulfilment").map_err(db)?)?,
                delivery_town: r.try_get("delivery_town").map_err(db)?,
                route_id: r.try_get("delivery_route_id").map_err(db)?,
                route_name: r.try_get("route_name").map_err(db)?,
                requested_delivery_on: r.try_get("requested_delivery_on").map_err(db)?,
                confirmed_at: r.try_get("confirmed_at").map_err(db)?,
                line_count: r.try_get("line_count").map_err(db)?,
            })
        })
        .collect()
    }

    async fn create_run(&self, meta: &CommandMeta, input: &RunInput) -> AppResult<DeliveryRun> {
        const SCOPE: &str = "delivery.runs.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        check_stops(&mut tx, org, input, None).await?;
        let number: i32 = sqlx::query_scalar(
            "INSERT INTO delivery_run_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = delivery_run_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = DeliveryRunId::new();
        sqlx::query(
            "INSERT INTO delivery_runs
                 (id, organization_id, number, site_id, route_id, run_date, vehicle, driver, note,
                  created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $10)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(number)
        .bind(input.site.as_uuid())
        .bind(input.route_id)
        .bind(input.run_date)
        .bind(&input.vehicle)
        .bind(&input.driver)
        .bind(&input.note)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        insert_stops(&mut tx, org, id, &input.stops).await?;
        audit_run(
            &mut tx,
            meta,
            "delivery.run.created",
            id,
            None,
            json!({
                "number": number, "site_id": input.site, "run_date": input.run_date,
                "vehicle": input.vehicle, "driver": input.driver,
                "stops": stops_json(&input.stops),
            }),
        )
        .await?;
        let made = reload_run(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &made).await?;
        tx.commit().await.map_err(db)?;
        Ok(made)
    }

    async fn replace_run(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        expected_version: i32,
        input: &RunInput,
    ) -> AppResult<DeliveryRun> {
        const SCOPE: &str = "delivery.runs.replace";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        let run = locked_run(&mut tx, org, id, expected_version).await?;
        if run.status != RunStatus::Planned {
            return Err(AppError::InvalidState(format!(
                "{} is {}; only a planned run changes",
                run_code(run.number),
                run.status.as_str()
            )));
        }
        check_stops(&mut tx, org, input, Some(id)).await?;
        sqlx::query("DELETE FROM delivery_run_stops WHERE run_id = $1")
            .bind(id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        insert_stops(&mut tx, org, id, &input.stops).await?;
        sqlx::query(
            "UPDATE delivery_runs
             SET route_id = $2, run_date = $3, vehicle = $4, driver = $5, note = $6,
                 updated_by = $7, updated_at = now(), version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(input.route_id)
        .bind(input.run_date)
        .bind(&input.vehicle)
        .bind(&input.driver)
        .bind(&input.note)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_run(
            &mut tx,
            meta,
            "delivery.run.updated",
            id,
            None,
            json!({
                "run_date": input.run_date, "vehicle": input.vehicle, "driver": input.driver,
                "stops": stops_json(&input.stops),
            }),
        )
        .await?;
        let after = reload_run(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn run(
        &self,
        organization: OrganizationId,
        id: DeliveryRunId,
    ) -> AppResult<Option<DeliveryRun>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_run(&mut conn, organization, id, false).await
    }

    async fn runs(
        &self,
        organization: OrganizationId,
        filter: &RunFilter,
    ) -> AppResult<Vec<RunSummary>> {
        sqlx::query(
            "SELECT dr.id, dr.number, dr.site_id, r.name AS route_name, dr.run_date, dr.vehicle,
                    dr.driver, dr.status::text AS status,
                    (SELECT count(*) FROM delivery_run_stops s WHERE s.run_id = dr.id) AS stops,
                    (SELECT count(*) FROM delivery_run_stops s
                     WHERE s.run_id = dr.id AND s.status = 'pending') AS pending
             FROM delivery_runs dr
             LEFT JOIN delivery_routes r ON r.organization_id = dr.organization_id AND r.id = dr.route_id
             WHERE dr.organization_id = $1
               AND ($2::uuid IS NULL OR dr.site_id = $2)
               AND ($3::text IS NULL OR dr.status::text = $3)
               AND ($4::date IS NULL OR dr.run_date = $4)
               AND ($6::uuid[] IS NULL OR dr.site_id = ANY($6))
             ORDER BY dr.run_date DESC, dr.number DESC LIMIT $5",
        )
        .bind(organization.as_uuid())
        .bind(filter.site.map(|s| s.as_uuid()))
        .bind(filter.status.map(|s| s.as_str().to_owned()))
        .bind(filter.run_date)
        .bind(filter.limit)
        .bind(
            filter
                .sites
                .as_ref()
                .map(|s| s.iter().map(|b| b.as_uuid()).collect::<Vec<_>>()),
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(RunSummary {
                id: DeliveryRunId::from_uuid(r.try_get("id").map_err(db)?),
                number: r.try_get("number").map_err(db)?,
                site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
                route_name: r.try_get("route_name").map_err(db)?,
                run_date: r.try_get("run_date").map_err(db)?,
                vehicle: r.try_get("vehicle").map_err(db)?,
                driver: r.try_get("driver").map_err(db)?,
                status: stored(&r.try_get::<String, _>("status").map_err(db)?)?,
                stop_count: r.try_get("stops").map_err(db)?,
                pending_count: r.try_get("pending").map_err(db)?,
            })
        })
        .collect()
    }

    #[allow(clippy::too_many_lines)]
    async fn cancel_run(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<DeliveryRun> {
        const SCOPE: &str = "delivery.runs.cancel";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        let run = locked_run(&mut tx, org, id, expected_version).await?;
        if run.status != RunStatus::Planned {
            return Err(AppError::InvalidState(format!(
                "{} is {}; only a planned run is cancelled",
                run_code(run.number),
                run.status.as_str()
            )));
        }
        sqlx::query("DELETE FROM delivery_run_stops WHERE run_id = $1")
            .bind(id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        sqlx::query(
            "UPDATE delivery_runs
             SET status = 'cancelled', cancelled_by = $2, cancelled_at = now(),
                 cancel_reason = $3, updated_by = $2, updated_at = now(), version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(user.as_uuid())
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_run(
            &mut tx,
            meta,
            "delivery.run.cancelled",
            id,
            Some(reason),
            json!({"stops": run.stops.iter().map(|s| json!({
                "stop_no": s.stop_no, "order_id": s.order_id, "transfer_id": s.transfer_id,
            })).collect::<Vec<_>>()}),
        )
        .await?;
        let after = reload_run(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn dispatch_run(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        expected_version: i32,
    ) -> AppResult<DeliveryRun> {
        const SCOPE: &str = "delivery.runs.dispatch";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        let run = locked_run(&mut tx, org, id, expected_version).await?;
        if run.status != RunStatus::Planned {
            return Err(AppError::InvalidState(format!(
                "{} is already {}",
                run_code(run.number),
                run.status.as_str()
            )));
        }
        if run.stops.is_empty() {
            return Err(AppError::InvalidState(format!(
                "{} has no stops left; add stops or cancel it",
                run_code(run.number)
            )));
        }
        // Stop ids (each posting's source) and the orders, locked in id order.
        let stop_ids: BTreeMap<i32, Uuid> = sqlx::query_as::<_, (i32, Uuid)>(
            "SELECT stop_no, id FROM delivery_run_stops WHERE run_id = $1",
        )
        .bind(id.as_uuid())
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?
        .into_iter()
        .collect();
        let mut orders: Vec<(SalesOrderId, Uuid)> = run
            .stops
            .iter()
            .filter_map(|s| Some((s.order_id?, *stop_ids.get(&s.stop_no)?)))
            .collect();
        orders.sort_by_key(|(o, _)| o.as_uuid());
        let mut numbers = BTreeMap::new();
        for (o, _) in &orders {
            let wo = load_order(&mut tx, org, *o, true)
                .await?
                .ok_or(AppError::NotFound("sales order"))?;
            if wo.status == OrderStatus::Cancelled || wo.lines.iter().all(|l| l.packed == 0) {
                return Err(AppError::InvalidState(format!(
                    "{} is no longer packed; take it off {}",
                    order_code(wo.number),
                    run_code(run.number)
                )));
            }
            numbers.insert(*o, wo.number);
        }
        for s in &run.stops {
            if let Some(t) = s.transfer_id {
                let status: String = sqlx::query_scalar(
                    "SELECT status::text FROM transfers WHERE organization_id = $1 AND id = $2",
                )
                .bind(org.as_uuid())
                .bind(t.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                if status != "dispatched" {
                    return Err(AppError::InvalidState(format!(
                        "TR-{:05} is {status}; take it off {}",
                        s.transfer_number.unwrap_or_default(),
                        run_code(run.number)
                    )));
                }
            }
        }
        let ids: Vec<Uuid> = orders.iter().map(|(o, _)| o.as_uuid()).collect();
        let rows: Vec<(Uuid, Uuid, Uuid, i64)> = sqlx::query_as(
            "SELECT s.order_id, l.sku_id, s.batch_id, s.packed
             FROM sales_order_stock s
             JOIN sales_order_lines l ON l.order_id = s.order_id AND l.line_no = s.line_no
             WHERE s.order_id = ANY($1) AND s.packed > 0",
        )
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        let skus: BTreeSet<SkuId> = rows.iter().map(|r| SkuId::from_uuid(r.1)).collect();
        lock_skus(&mut tx, org, run.site_id, &skus).await?;
        let units = base_units(&mut tx, org, &skus).await?;
        let mut postings = Vec::new();
        if !orders.is_empty() {
            let staging = dispatch_location(&mut tx, org, run.site_id).await?;
            let transit = transit_location(&mut tx, org, run.site_id).await?;
            for (o, stop) in &orders {
                let mut entries: BTreeMap<(LocationId, SkuId, BatchId, StockBucket), i64> =
                    BTreeMap::new();
                for (order, sku, batch, n) in &rows {
                    if *order != o.as_uuid() {
                        continue;
                    }
                    let (sku, batch) = (SkuId::from_uuid(*sku), BatchId::from_uuid(*batch));
                    *entries
                        .entry((staging, sku, batch, StockBucket::Available))
                        .or_default() -= n;
                    *entries
                        .entry((transit, sku, batch, StockBucket::Available))
                        .or_default() += n;
                }
                let posted = post(
                    &mut tx,
                    meta,
                    user,
                    run.site_id,
                    PostingKind::SalesDispatch,
                    ("delivery_dispatch", *stop),
                    None,
                    &entries,
                    &units,
                )
                .await?;
                postings.push(json!({"order_id": o, "posting_id": posted.id}));
            }
            sqlx::query(
                "UPDATE sales_order_stock SET in_transit = in_transit + packed, packed = 0
                 WHERE order_id = ANY($1) AND packed > 0",
            )
            .bind(&ids)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            sqlx::query(
                "UPDATE sales_order_lines
                 SET in_transit_quantity = in_transit_quantity + packed_quantity,
                     packed_quantity = 0
                 WHERE order_id = ANY($1) AND packed_quantity > 0",
            )
            .bind(&ids)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            for (o, _) in &orders {
                set_progress(&mut tx, *o, user, "Dispatched").await?;
            }
        }
        sqlx::query(
            "UPDATE delivery_runs
             SET status = 'dispatched', dispatched_by = $2, dispatched_at = now(),
                 updated_by = $2, updated_at = now(), version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_run(
            &mut tx,
            meta,
            "delivery.run.dispatched",
            id,
            None,
            json!({"postings": postings, "orders": numbers.values().collect::<Vec<_>>()}),
        )
        .await?;
        let after = reload_run(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        commit_ledger(tx).await?;
        Ok(after)
    }

    #[allow(clippy::too_many_lines)]
    async fn record_outcome(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        stop_no: i32,
        input: &OutcomeInput,
    ) -> AppResult<DeliveryRun> {
        const SCOPE: &str = "delivery.runs.outcome";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        let run = locked_run(&mut tx, org, id, input.expected_version).await?;
        if run.status != RunStatus::Dispatched {
            return Err(AppError::InvalidState(format!(
                "{} is {}; outcomes are recorded once it is dispatched",
                run_code(run.number),
                run.status.as_str()
            )));
        }
        let stop = run
            .stops
            .iter()
            .find(|s| s.stop_no == stop_no)
            .ok_or(AppError::NotFound("stop"))?
            .clone();
        if stop.status != StopStatus::Pending {
            return Err(AppError::InvalidState(format!(
                "stop {stop_no} of {} is already recorded",
                run_code(run.number)
            )));
        }
        let stop_id: Uuid = sqlx::query_scalar(
            "SELECT id FROM delivery_run_stops WHERE run_id = $1 AND stop_no = $2",
        )
        .bind(id.as_uuid())
        .bind(stop_no)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        // A delivery is dated no earlier than the day the run left (the site's local date):
        // an earlier date would let a balance that predates the delivery cover it (G11).
        let dispatched_on: time::Date = sqlx::query_scalar(
            "SELECT (dr.dispatched_at AT TIME ZONE b.timezone)::date
             FROM delivery_runs dr
             JOIN branches b ON b.organization_id = dr.organization_id AND b.id = dr.site_id
             WHERE dr.id = $1",
        )
        .bind(id.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let delivered_on = input
            .delivered_on
            .unwrap_or_else(|| run.run_date.max(dispatched_on));
        if delivered_on < dispatched_on {
            return Err(AppError::field(
                "delivered_on",
                format!("not before the run left on {dispatched_on}"),
            ));
        }
        let mut stop_lines: Vec<StopLine> = Vec::new();
        let mut changes = json!({"stop_no": stop_no, "outcome": input.status.as_str()});
        match (stop.kind, stop.order_id) {
            (StopKind::Transfer, _) => {
                if input.status == StopStatus::PartlyDelivered || !input.lines.is_empty() {
                    return Err(AppError::field(
                        "outcome",
                        "a transfer is delivered or not; its branch records what it received",
                    ));
                }
            }
            (StopKind::Order, Some(order)) => {
                // Goods travel unpaid but are not handed over unpaid (F4).
                super::payment_on_delivery::check_delivery_payment(
                    &mut tx,
                    meta,
                    id,
                    stop_id,
                    order,
                    matches!(
                        input.status,
                        StopStatus::Delivered | StopStatus::PartlyDelivered
                    ),
                    input.collected.as_ref(),
                )
                .await?;
                let o = load_order(&mut tx, org, order, true)
                    .await?
                    .ok_or(AppError::NotFound("sales order"))?;
                let road: Vec<RoadRow> = sqlx::query(
                    "SELECT s.line_no, l.sku_id, s.batch_id, s.location_id, s.in_transit,
                            batch_expired(s.batch_id, $2) AS expired
                     FROM sales_order_stock s
                     JOIN sales_order_lines l ON l.order_id = s.order_id AND l.line_no = s.line_no
                     JOIN batches b ON b.id = s.batch_id
                     JOIN locations loc ON loc.id = s.location_id
                     WHERE s.order_id = $1 AND s.in_transit > 0
                     ORDER BY s.line_no, b.expires_on, loc.code, s.batch_id",
                )
                .bind(order.as_uuid())
                .bind(run.site_id.as_uuid())
                .fetch_all(&mut *tx)
                .await
                .map_err(db)?
                .iter()
                .map(|r| {
                    Ok(RoadRow {
                        line_no: r.try_get("line_no").map_err(db)?,
                        sku: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
                        batch: BatchId::from_uuid(r.try_get("batch_id").map_err(db)?),
                        location: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
                        base: r.try_get("in_transit").map_err(db)?,
                        expired: r.try_get("expired").map_err(db)?,
                    })
                })
                .collect::<AppResult<_>>()?;
                let on_road: Vec<(i32, i64)> = o
                    .lines
                    .iter()
                    .filter(|l| l.in_transit > 0)
                    .map(|l| (l.line_no, l.in_transit))
                    .collect();
                if on_road.is_empty() {
                    return Err(AppError::InvalidState(format!(
                        "{} has nothing on the road",
                        order_code(o.number)
                    )));
                }
                let outcomes =
                    stop_outcome(input.status, input.failure_reason, &on_road, &input.lines)
                        .map_err(|e| AppError::field(e.field, e.message))?;
                let skus: BTreeSet<SkuId> = road.iter().map(|r| r.sku).collect();
                lock_skus(&mut tx, org, run.site_id, &skus).await?;
                let units = base_units(&mut tx, org, &skus).await?;
                let staging = dispatch_location(&mut tx, org, run.site_id).await?;
                let transit = transit_location(&mut tx, org, run.site_id).await?;
                type Entries = BTreeMap<(LocationId, SkuId, BatchId, StockBucket), i64>;
                let mut issue: Entries = BTreeMap::new();
                let mut back: Entries = BTreeMap::new();
                // Per stock row: (delivered, back to packed, gone) in base units.
                let mut row_moves: Vec<(usize, i64, i64, i64)> = Vec::new();
                for out in &outcomes {
                    let line = o
                        .lines
                        .iter()
                        .find(|l| l.line_no == out.line_no)
                        .ok_or_else(|| AppError::internal("a line on the road was not read"))?;
                    let idx: Vec<usize> = road
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.line_no == out.line_no)
                        .map(|(i, _)| i)
                        .collect();
                    let mut left: BTreeMap<usize, i64> =
                        idx.iter().map(|&i| (i, road[i].base)).collect();
                    let mut take = |units: i64| -> Vec<(usize, i64)> {
                        let rows: Vec<(usize, i64)> = idx.iter().map(|&i| (i, left[&i])).collect();
                        let got = take_in_order(&rows, units * line.per_unit);
                        for (i, n) in &got {
                            *left.get_mut(i).expect("row of the line") -= n;
                        }
                        got
                    };
                    let delivered = take(out.delivered);
                    let refused = take(out.refused);
                    let damaged = take(out.damaged);
                    let returned = take(out.returned);
                    let mut expired_units = 0;
                    for (i, n) in &delivered {
                        let r = &road[*i];
                        *issue
                            .entry((transit, r.sku, r.batch, StockBucket::Available))
                            .or_default() -= n;
                        row_moves.push((*i, *n, 0, 0));
                    }
                    for (group, bucket) in [
                        (&refused, StockBucket::Quarantine),
                        // G8: refused or damaged goods wait in quarantine for a decision.
                        (&damaged, StockBucket::Quarantine),
                    ] {
                        for (i, n) in group {
                            let r = &road[*i];
                            *back
                                .entry((transit, r.sku, r.batch, StockBucket::Available))
                                .or_default() -= n;
                            *back
                                .entry((r.location, r.sku, r.batch, bucket))
                                .or_default() += n;
                            row_moves.push((*i, 0, 0, *n));
                        }
                    }
                    for (i, n) in &returned {
                        let r = &road[*i];
                        *back
                            .entry((transit, r.sku, r.batch, StockBucket::Available))
                            .or_default() -= n;
                        if r.expired {
                            // Expired on the road: to the expired bucket where it was picked,
                            // out of the order.
                            *back
                                .entry((r.location, r.sku, r.batch, StockBucket::Expired))
                                .or_default() += n;
                            row_moves.push((*i, 0, 0, *n));
                            expired_units += n / line.per_unit;
                        } else {
                            *back
                                .entry((staging, r.sku, r.batch, StockBucket::Available))
                                .or_default() += n;
                            row_moves.push((*i, 0, *n, 0));
                        }
                    }
                    let gone = out.refused + out.damaged + expired_units;
                    let cancel_reason = if out.refused > 0 {
                        "Refused at delivery"
                    } else if out.damaged > 0 {
                        "Damaged at delivery"
                    } else {
                        "Expired on the road"
                    };
                    sqlx::query(
                        "UPDATE sales_order_lines
                         SET in_transit_quantity = in_transit_quantity - $3,
                             delivered_quantity = delivered_quantity + $4,
                             packed_quantity = packed_quantity + $5,
                             picked_quantity = picked_quantity - $6,
                             cancelled_quantity = cancelled_quantity + $6,
                             cancel_reason = CASE WHEN $6 > 0 THEN COALESCE(cancel_reason, $7)
                                                  ELSE cancel_reason END
                         WHERE order_id = $1 AND line_no = $2",
                    )
                    .bind(order.as_uuid())
                    .bind(out.line_no)
                    .bind(out.delivered + out.returned + out.refused + out.damaged)
                    .bind(out.delivered)
                    .bind(out.returned - expired_units)
                    .bind(gone)
                    .bind(cancel_reason)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                    if out.delivered > 0 {
                        sqlx::query(
                            "INSERT INTO sales_deliveries
                                 (id, organization_id, order_id, line_no, quantity, delivered_on,
                                  stop_id, recorded_by)
                             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                        )
                        .bind(Uuid::now_v7())
                        .bind(org.as_uuid())
                        .bind(order.as_uuid())
                        .bind(out.line_no)
                        .bind(out.delivered)
                        .bind(delivered_on)
                        .bind(stop_id)
                        .bind(user.as_uuid())
                        .execute(&mut *tx)
                        .await
                        .map_err(db)?;
                    }
                    stop_lines.push(StopLine {
                        line_no: out.line_no,
                        delivered: out.delivered,
                        returned: out.returned,
                        refused: out.refused,
                        damaged: out.damaged,
                    });
                }
                for (i, delivered, packed, _gone) in &row_moves {
                    let r = &road[*i];
                    let total = delivered + packed + _gone;
                    sqlx::query(
                        "UPDATE sales_order_stock
                         SET in_transit = in_transit - $5, delivered = delivered + $6,
                             packed = packed + $7
                         WHERE order_id = $1 AND line_no = $2 AND batch_id = $3 AND location_id = $4",
                    )
                    .bind(order.as_uuid())
                    .bind(r.line_no)
                    .bind(r.batch.as_uuid())
                    .bind(r.location.as_uuid())
                    .bind(total)
                    .bind(delivered)
                    .bind(packed)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                }
                let mut postings = serde_json::Map::new();
                if !issue.is_empty() {
                    let posted = post(
                        &mut tx,
                        meta,
                        user,
                        run.site_id,
                        PostingKind::SalesDelivery,
                        ("delivery_issue", stop_id),
                        None,
                        &issue,
                        &units,
                    )
                    .await?;
                    postings.insert("delivery".into(), json!(posted.id));
                }
                if back.values().any(|n| *n != 0) {
                    let posted = post(
                        &mut tx,
                        meta,
                        user,
                        run.site_id,
                        PostingKind::DeliveryReturn,
                        ("delivery_return", stop_id),
                        input.reason.as_deref(),
                        &back,
                        &units,
                    )
                    .await?;
                    postings.insert("return".into(), json!(posted.id));
                }
                set_progress(&mut tx, order, user, "Not delivered").await?;
                changes = json!({
                    "stop_no": stop_no, "outcome": input.status.as_str(), "order_id": order,
                    "lines": stop_lines, "postings": postings, "delivered_on": delivered_on,
                });
            }
            (StopKind::Order, None) => {
                return Err(AppError::internal("an order stop without its order"));
            }
        }
        let delivered = matches!(
            input.status,
            StopStatus::Delivered | StopStatus::PartlyDelivered
        );
        sqlx::query(
            "UPDATE delivery_run_stops
             SET status = $2::delivery_stop_status,
                 failure_reason = $3::delivery_failure_reason, reason = $4, received_by = $5,
                 delivered_on = $6, lines = $7, recorded_by = $8, recorded_at = now()
             WHERE id = $1",
        )
        .bind(stop_id)
        .bind(input.status.as_str())
        .bind(input.failure_reason.map(|f| f.as_str()))
        .bind(&input.reason)
        .bind(if delivered {
            input.received_by.clone()
        } else {
            None
        })
        .bind(delivered.then_some(delivered_on))
        .bind(serde_json::to_value(&stop_lines).map_err(AppError::internal)?)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "UPDATE delivery_runs
             SET status = CASE WHEN EXISTS (SELECT 1 FROM delivery_run_stops s
                                            WHERE s.run_id = $1 AND s.status = 'pending')
                               THEN status ELSE 'completed'::delivery_run_status END,
                 completed_at = CASE WHEN EXISTS (SELECT 1 FROM delivery_run_stops s
                                                  WHERE s.run_id = $1 AND s.status = 'pending')
                                     THEN completed_at ELSE now() END,
                 updated_by = $2, updated_at = now(), version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_run(
            &mut tx,
            meta,
            "delivery.run.stop_recorded",
            id,
            input
                .reason
                .as_deref()
                .or(input.failure_reason.map(|f| f.as_str())),
            changes,
        )
        .await?;
        let after = reload_run(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        commit_ledger(tx).await?;
        Ok(after)
    }

    async fn put_scan(
        &self,
        meta: &CommandMeta,
        id: DeliveryRunId,
        stop_no: i32,
        content_type: &str,
        bytes: &[u8],
    ) -> AppResult<DeliveryRun> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let run = load_run(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("delivery run"))?;
        if !run.stops.iter().any(|s| s.stop_no == stop_no) {
            return Err(AppError::NotFound("stop"));
        }
        sqlx::query(
            "UPDATE delivery_run_stops
             SET scan = $3, scan_content_type = $4, scan_uploaded_by = $5, scan_uploaded_at = now()
             WHERE run_id = $1 AND stop_no = $2",
        )
        .bind(id.as_uuid())
        .bind(stop_no)
        .bind(bytes)
        .bind(content_type)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_run(
            &mut tx,
            meta,
            "delivery.run.scan_kept",
            id,
            None,
            json!({"stop_no": stop_no, "content_type": content_type, "size": bytes.len()}),
        )
        .await?;
        let after = reload_run(&mut tx, org, id).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn scan(
        &self,
        organization: OrganizationId,
        id: DeliveryRunId,
        stop_no: i32,
    ) -> AppResult<Option<(String, Vec<u8>)>> {
        sqlx::query_as(
            "SELECT s.scan_content_type, s.scan FROM delivery_run_stops s
             JOIN delivery_runs dr ON dr.id = s.run_id
             WHERE dr.organization_id = $1 AND dr.id = $2 AND s.stop_no = $3
               AND s.scan IS NOT NULL",
        )
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .bind(stop_no)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)
    }
}

/// Puts an order's staged and packed stock back where it was picked from (`pick_return`),
/// for the lines given (all lines when `None`), and returns the units per line taken out of
/// the order. The caller holds the order's row lock.
pub(crate) async fn return_picked(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    site: BranchId,
    order: SalesOrderId,
    line: Option<i32>,
    reason: &str,
) -> AppResult<BTreeMap<i32, i64>> {
    let org = meta.organization_id;
    let rows: Vec<(i32, Uuid, Uuid, Uuid, i64, i64, bool)> = sqlx::query_as(
        "SELECT s.line_no, l.sku_id, s.batch_id, s.location_id, s.staged + s.packed, l.per_unit,
                batch_expired(s.batch_id, $3)
         FROM sales_order_stock s
         JOIN sales_order_lines l ON l.order_id = s.order_id AND l.line_no = s.line_no
         WHERE s.order_id = $1 AND ($2::int IS NULL OR s.line_no = $2)
           AND s.staged + s.packed > 0",
    )
    .bind(order.as_uuid())
    .bind(line)
    .bind(site.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut units_by_line: BTreeMap<i32, i64> = BTreeMap::new();
    if rows.is_empty() {
        return Ok(units_by_line);
    }
    let skus: BTreeSet<SkuId> = rows.iter().map(|r| SkuId::from_uuid(r.1)).collect();
    lock_skus(conn, org, site, &skus).await?;
    let units = base_units(conn, org, &skus).await?;
    let staging = dispatch_location(conn, org, site).await?;
    let mut entries: BTreeMap<(LocationId, SkuId, BatchId, StockBucket), i64> = BTreeMap::new();
    for (line_no, sku, batch, location, base, per_unit, expired) in &rows {
        let (sku, batch) = (SkuId::from_uuid(*sku), BatchId::from_uuid(*batch));
        *entries
            .entry((staging, sku, batch, StockBucket::Available))
            .or_default() -= base;
        let bucket = if *expired {
            StockBucket::Expired
        } else {
            StockBucket::Available
        };
        *entries
            .entry((LocationId::from_uuid(*location), sku, batch, bucket))
            .or_default() += base;
        *units_by_line.entry(*line_no).or_default() += base / per_unit;
    }
    post(
        conn,
        meta,
        user,
        site,
        PostingKind::PickReturn,
        ("pick_return", Uuid::now_v7()),
        Some(reason),
        &entries,
        &units,
    )
    .await?;
    sqlx::query(
        "UPDATE sales_order_stock SET staged = 0, packed = 0
         WHERE order_id = $1 AND ($2::int IS NULL OR line_no = $2) AND staged + packed > 0",
    )
    .bind(order.as_uuid())
    .bind(line)
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    sqlx::query(
        "UPDATE sales_order_lines
         SET picked_quantity = picked_quantity - staged_quantity - packed_quantity,
             staged_quantity = 0, packed_quantity = 0
         WHERE order_id = $1 AND ($2::int IS NULL OR line_no = $2)
           AND staged_quantity + packed_quantity > 0",
    )
    .bind(order.as_uuid())
    .bind(line)
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    release_planned_stop(conn, meta, order).await?;
    Ok(units_by_line)
}

/// Takes an order off a planned run once nothing of it is packed any more (a cancel), so the
/// run can still be dispatched and the order can join another. The run row is not locked
/// (dispatch locks the run before its orders; this runs under the order's lock), so the run's
/// version does not change; dispatch re-reads its stops under its own lock.
pub(crate) async fn release_planned_stop(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    order: SalesOrderId,
) -> AppResult<()> {
    let removed: Vec<(Uuid, i32)> = sqlx::query_as(
        "DELETE FROM delivery_run_stops s
         USING delivery_runs r
         WHERE r.id = s.run_id AND r.status = 'planned'
           AND s.order_id = $1 AND s.status = 'pending'
           AND NOT EXISTS (SELECT 1 FROM sales_order_lines l
                           WHERE l.order_id = $1 AND l.packed_quantity > 0)
         RETURNING s.run_id, s.stop_no",
    )
    .bind(order.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for (run, stop_no) in removed {
        audit_run(
            conn,
            meta,
            "delivery.run.stop_removed",
            DeliveryRunId::from_uuid(run),
            Some("order cancelled"),
            json!({"stop_no": stop_no, "order_id": order}),
        )
        .await?;
    }
    Ok(())
}
