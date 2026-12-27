//! Put-away and refill (migration `20261226000016_put_away_and_refill`, ADR 0022).

use std::str::FromStr;

use medina_application::context::CommandMeta;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_application::ports::put_away::{
    BinCandidate, HandlingUnit, LocationInfo, PickBinSetting, ProductStorage, PutAwayDone,
    PutAwayPlan, PutAwayStore, RefillSource, RefillTake, SetPickBin, UnitLine, UnitRef,
    WaitingStock, WarehouseTask,
};
use medina_application::{AppError, AppResult};
use medina_domain::bins::ZoneType;
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{PostingKind, StockBucket};
use medina_domain::put_away::Storage;
use medina_domain::shared::ids::{BatchId, BranchId, LocationId, OrganizationId, SkuId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::finance::user;
use super::inventory::{commit_ledger, post_in};
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db, peek,
};

const PUT_AWAY_SOURCE: &str = "put_away";
const REFILL_SOURCE: &str = "refill";

fn zone(r: &PgRow, column: &str) -> AppResult<ZoneType> {
    let z: String = r.try_get(column).map_err(db)?;
    ZoneType::from_str(&z).map_err(|_| AppError::internal(format!("unknown zone type {z}")))
}

fn setting_error(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, name)) if name.starts_with("pick_bin_settings") => AppError::Precondition {
            code: "PICK_BIN_SETTING",
            message: e
                .as_database_error()
                .map(|d| d.message().to_owned())
                .unwrap_or_default(),
        },
        _ => db(e),
    }
}

const TASK_SELECT: &str = "SELECT t.id, t.branch_id, t.kind, t.status, t.sku_id, s.stock_code::text AS sku_code,
        COALESCE(p.name, p.display_label) AS product_name, s.base_unit AS base_unit, t.to_location_id,
        tl.code AS to_code, t.quantity, t.from_location_id, fl.code AS from_code,
        ll.code AS lift_code, t.batch_id, bt.lot_number, t.moved_quantity, t.lot_reason,
        cu.display_name AS created_by_name, t.created_at, du.display_name AS done_by_name,
        t.done_at, t.cancel_reason, t.version
     FROM warehouse_tasks t
     JOIN skus s ON s.id = t.sku_id
     JOIN products p ON p.id = s.product_id
     JOIN locations tl ON tl.id = t.to_location_id
     LEFT JOIN locations fl ON fl.id = t.from_location_id
     LEFT JOIN locations ll ON ll.id = t.lift_location_id
     LEFT JOIN batches bt ON bt.id = t.batch_id
     LEFT JOIN users cu ON cu.id = t.created_by
     LEFT JOIN users du ON du.id = t.done_by
     WHERE t.organization_id = $1";

fn task_row(r: &PgRow) -> AppResult<WarehouseTask> {
    Ok(WarehouseTask {
        id: r.try_get("id").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        kind: r.try_get("kind").map_err(db)?,
        status: r.try_get("status").map_err(db)?,
        sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
        sku_code: r.try_get("sku_code").map_err(db)?,
        product_name: r.try_get("product_name").map_err(db)?,
        base_unit: r.try_get("base_unit").map_err(db)?,
        to_location_id: LocationId::from_uuid(r.try_get("to_location_id").map_err(db)?),
        to_code: r.try_get("to_code").map_err(db)?,
        quantity: r.try_get("quantity").map_err(db)?,
        from_location_id: r
            .try_get::<Option<Uuid>, _>("from_location_id")
            .map_err(db)?
            .map(LocationId::from_uuid),
        from_code: r.try_get("from_code").map_err(db)?,
        lift_code: r.try_get("lift_code").map_err(db)?,
        batch_id: r
            .try_get::<Option<Uuid>, _>("batch_id")
            .map_err(db)?
            .map(BatchId::from_uuid),
        lot_number: r.try_get("lot_number").map_err(db)?,
        moved_quantity: r.try_get("moved_quantity").map_err(db)?,
        lot_reason: r.try_get("lot_reason").map_err(db)?,
        created_by_name: r.try_get("created_by_name").map_err(db)?,
        created_at: r.try_get("created_at").map_err(db)?,
        done_by_name: r.try_get("done_by_name").map_err(db)?,
        done_at: r.try_get("done_at").map_err(db)?,
        cancel_reason: r.try_get("cancel_reason").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
        sources: Vec::new(),
    })
}

async fn task_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<WarehouseTask>> {
    sqlx::query(sqlx::AssertSqlSafe(format!("{TASK_SELECT} AND t.id = $2")))
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(task_row)
        .transpose()
}

/// Locks the task and checks its version.
async fn lock_task(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
    expected: i32,
) -> AppResult<(String, i32)> {
    let row: Option<(String, i32)> = sqlx::query_as(
        "SELECT status, version FROM warehouse_tasks
         WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    let (status, version) = row.ok_or(AppError::NotFound("task"))?;
    check_version(version, expected)?;
    Ok((status, version))
}

/// A bin move of one lot, from one location to another, in base units.
#[allow(clippy::too_many_arguments)]
fn bin_move(
    site: BranchId,
    source: &str,
    id: Uuid,
    sku: SkuId,
    batch: BatchId,
    from: LocationId,
    to: LocationId,
    quantity: i64,
    unit: &str,
) -> AppResult<NewPosting> {
    let unit = UnitCode::parse("unit", unit).map_err(AppError::internal)?;
    let line = |location_id, quantity| PostingLine {
        location_id,
        sku_id: sku,
        batch: BatchRef::Id(batch),
        bucket: StockBucket::Available,
        quantity,
        unit: unit.clone(),
    };
    Ok(NewPosting {
        site,
        kind: PostingKind::BinMove,
        source: PostingSource {
            kind: source.into(),
            id,
        },
        reason: None,
        lines: vec![line(from, -quantity), line(to, quantity)],
    })
}

async fn raise_refill(
    conn: &mut PgConnection,
    org: OrganizationId,
    bin: LocationId,
) -> AppResult<()> {
    sqlx::query("SELECT raise_refill_task($1, $2)")
        .bind(org.as_uuid())
        .bind(bin.as_uuid())
        .execute(conn)
        .await
        .map_err(db)?;
    Ok(())
}

async fn setting_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    filter: &str,
    id: Uuid,
) -> AppResult<Vec<PickBinSetting>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT st.location_id, l.code AS location_code, st.sku_id, s.stock_code::text AS sku_code,
                COALESCE(p.name, p.display_label) AS product_name, s.base_unit AS base_unit, st.min_units,
                st.max_units, st.version,
                COALESCE((SELECT sum(b.quantity) FROM stock_balances b
                          WHERE b.organization_id = st.organization_id
                            AND b.location_id = st.location_id AND b.sku_id = st.sku_id
                            AND b.bucket = 'available'), 0)::bigint AS on_hand,
                (SELECT t.id FROM warehouse_tasks t
                 WHERE t.to_location_id = st.location_id AND t.kind = 'refill'
                   AND t.status IN ('open', 'in_lift')) AS open_task_id
         FROM pick_bin_settings st
         JOIN locations l ON l.id = st.location_id
         JOIN skus s ON s.id = st.sku_id
         JOIN products p ON p.id = s.product_id
         WHERE st.organization_id = $1 AND {filter}
         ORDER BY l.pick_sequence NULLS LAST, l.code"
    )))
    .bind(org.as_uuid())
    .bind(id)
    .fetch_all(conn)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            Ok(PickBinSetting {
                location_id: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
                location_code: r.try_get("location_code").map_err(db)?,
                sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
                sku_code: r.try_get("sku_code").map_err(db)?,
                product_name: r.try_get("product_name").map_err(db)?,
                base_unit: r.try_get("base_unit").map_err(db)?,
                min_units: r.try_get("min_units").map_err(db)?,
                max_units: r.try_get("max_units").map_err(db)?,
                on_hand: r.try_get("on_hand").map_err(db)?,
                open_task_id: r.try_get("open_task_id").map_err(db)?,
                version: r.try_get("version").map_err(db)?,
            })
        })
        .collect()
}

impl PutAwayStore for PgDirectory {
    async fn replayed_put_away(&self, meta: &CommandMeta) -> AppResult<Option<PutAwayDone>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        peek(&mut conn, meta, "warehouse.put_away").await
    }

    async fn replayed_task(
        &self,
        meta: &CommandMeta,
        scope: &'static str,
    ) -> AppResult<Option<WarehouseTask>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        peek(&mut conn, meta, scope).await
    }

    async fn waiting_stock(
        &self,
        org: OrganizationId,
        site: BranchId,
    ) -> AppResult<Vec<WaitingStock>> {
        let rows = sqlx::query(
            "SELECT b.location_id, l.code AS location_code, l.zone_type, b.sku_id,
                    s.stock_code::text AS sku_code, COALESCE(p.name, p.display_label) AS product_name, b.batch_id, bt.lot_number,
                    bt.expires_on, b.quantity, s.base_unit AS base_unit,
                    COALESCE(pp.cold_chain, false) AS cold_chain, h.is_controlled,
                    COALESCE((SELECT jsonb_agg(jsonb_build_object('id', u.id, 'sscc', u.sscc,
                                                                  'kind', u.kind) ORDER BY u.sscc)
                              FROM handling_units u
                              WHERE u.organization_id = b.organization_id
                                AND u.location_id = b.location_id AND u.status = 'received'
                                AND EXISTS (
                                    SELECT 1 FROM handling_unit_contents c
                                    JOIN purchase_order_lines o
                                      ON o.purchase_order_id = c.purchase_order_id
                                     AND o.line_no = c.order_line_no
                                    WHERE c.handling_unit_id = u.id AND o.sku_id = b.sku_id
                                      AND batch_lot_key(c.lot_number) = batch_lot_key(bt.lot_number))),
                             '[]'::jsonb) AS units
             FROM stock_balances b
             JOIN locations l ON l.id = b.location_id
             JOIN skus s ON s.id = b.sku_id
             JOIN products p ON p.id = s.product_id
             JOIN batches bt ON bt.id = b.batch_id
             LEFT JOIN product_profiles pp ON pp.organization_id = s.organization_id
                                          AND pp.product_id = s.product_id
             LEFT JOIN product_handling h ON h.organization_id = s.organization_id
                                         AND h.product_id = s.product_id
             WHERE b.organization_id = $1 AND b.branch_id = $2 AND b.bucket = 'available'
               AND b.quantity > 0
               AND l.zone_type IN ('receiving', 'quarantine', 'hold', 'staging')
             ORDER BY bt.expires_on, l.code, p.name",
        )
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let units: serde_json::Value = r.try_get("units").map_err(db)?;
                Ok(WaitingStock {
                    location_id: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
                    location_code: r.try_get("location_code").map_err(db)?,
                    zone_type: zone(r, "zone_type")?,
                    sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
                    sku_code: r.try_get("sku_code").map_err(db)?,
                    product_name: r.try_get("product_name").map_err(db)?,
                    batch_id: BatchId::from_uuid(r.try_get("batch_id").map_err(db)?),
                    lot_number: r.try_get("lot_number").map_err(db)?,
                    expires_on: r.try_get("expires_on").map_err(db)?,
                    quantity: r.try_get("quantity").map_err(db)?,
                    base_unit: r.try_get("base_unit").map_err(db)?,
                    cold_chain: r.try_get("cold_chain").map_err(db)?,
                    controlled: r.try_get("is_controlled").map_err(db)?,
                    units: serde_json::from_value::<Vec<UnitRef>>(units)
                        .map_err(AppError::internal)?,
                })
            })
            .collect()
    }

    async fn product_storage(
        &self,
        org: OrganizationId,
        sku: SkuId,
    ) -> AppResult<Option<ProductStorage>> {
        let row = sqlx::query(
            "SELECT COALESCE(p.name, p.display_label) AS product_name, s.base_unit AS base_unit,
                    COALESCE(pp.cold_chain, false) AS cold_chain, h.is_controlled,
                    COALESCE(h.slow_mover, false) AS slow_mover, h.lookalike_key,
                    (SELECT u.numerator / u.denominator FROM sku_pack_levels pl
                     JOIN sku_uoms u ON u.organization_id = pl.organization_id
                                    AND u.sku_id = pl.sku_id AND u.unit_code = pl.case_unit_code
                                    AND u.status = 'approved'
                     WHERE pl.organization_id = s.organization_id AND pl.sku_id = s.id)::bigint
                        AS case_units
             FROM skus s
             JOIN products p ON p.id = s.product_id
             LEFT JOIN product_profiles pp ON pp.organization_id = s.organization_id
                                          AND pp.product_id = s.product_id
             LEFT JOIN product_handling h ON h.organization_id = s.organization_id
                                         AND h.product_id = s.product_id
             WHERE s.organization_id = $1 AND s.id = $2",
        )
        .bind(org.as_uuid())
        .bind(sku.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.map(|r| {
            Ok(ProductStorage {
                sku_id: sku,
                product_name: r.try_get("product_name").map_err(db)?,
                base_unit: r.try_get("base_unit").map_err(db)?,
                storage: Storage {
                    cold_chain: r.try_get("cold_chain").map_err(db)?,
                    controlled: r.try_get("is_controlled").map_err(db)?,
                    slow_mover: r.try_get("slow_mover").map_err(db)?,
                },
                lookalike_key: r.try_get("lookalike_key").map_err(db)?,
                case_units: r.try_get("case_units").map_err(db)?,
            })
        })
        .transpose()
    }

    async fn bins_of(
        &self,
        org: OrganizationId,
        site: BranchId,
        zone_type: ZoneType,
        sku: SkuId,
    ) -> AppResult<Vec<BinCandidate>> {
        let rows = sqlx::query(
            "SELECT l.id, l.code, l.zone_type, l.zone_code, l.aisle, l.bay, l.level,
                    l.pick_sequence, l.single_sku, l.max_units::bigint AS max_units,
                    COALESCE(sum(b.quantity), 0)::bigint AS on_hand,
                    COALESCE(array_agg(DISTINCT b.sku_id) FILTER (WHERE b.sku_id IS NOT NULL),
                             '{}') AS skus,
                    COALESCE(array_agg(DISTINCT h.lookalike_key)
                             FILTER (WHERE h.lookalike_key IS NOT NULL), '{}') AS lookalike_keys,
                    storage_refusal(l.organization_id, $4, l.id) AS refusal
             FROM locations l
             LEFT JOIN stock_balances b ON b.organization_id = l.organization_id
                                       AND b.location_id = l.id AND b.quantity > 0
             LEFT JOIN skus s ON s.id = b.sku_id
             LEFT JOIN product_handling h ON h.organization_id = s.organization_id
                                         AND h.product_id = s.product_id
             WHERE l.organization_id = $1 AND l.branch_id = $2 AND l.zone_type = $3
               AND l.zone_code IS NOT NULL AND l.active
             GROUP BY l.id
             ORDER BY l.pick_sequence NULLS LAST, l.code",
        )
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .bind(zone_type.as_str())
        .bind(sku.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let skus: Vec<Uuid> = r.try_get("skus").map_err(db)?;
                Ok(BinCandidate {
                    id: LocationId::from_uuid(r.try_get("id").map_err(db)?),
                    code: r.try_get("code").map_err(db)?,
                    zone_type: zone(r, "zone_type")?,
                    zone_code: r.try_get("zone_code").map_err(db)?,
                    aisle: r.try_get("aisle").map_err(db)?,
                    bay: r.try_get("bay").map_err(db)?,
                    level: r.try_get("level").map_err(db)?,
                    pick_sequence: r.try_get("pick_sequence").map_err(db)?,
                    single_sku: r.try_get("single_sku").map_err(db)?,
                    max_units: r.try_get("max_units").map_err(db)?,
                    on_hand: r.try_get("on_hand").map_err(db)?,
                    skus: skus.into_iter().map(SkuId::from_uuid).collect(),
                    lookalike_keys: r.try_get("lookalike_keys").map_err(db)?,
                    refusal: r.try_get("refusal").map_err(db)?,
                })
            })
            .collect()
    }

    async fn location_info(
        &self,
        org: OrganizationId,
        id: LocationId,
    ) -> AppResult<Option<LocationInfo>> {
        let row = sqlx::query(
            "SELECT id, branch_id, code, zone_type, hall, zone_code, active FROM locations
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.map(|r| {
            Ok(LocationInfo {
                id,
                branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
                code: r.try_get("code").map_err(db)?,
                zone_type: zone(&r, "zone_type")?,
                hall: r.try_get("hall").map_err(db)?,
                zone_code: r.try_get("zone_code").map_err(db)?,
                active: r.try_get("active").map_err(db)?,
            })
        })
        .transpose()
    }

    async fn available(
        &self,
        org: OrganizationId,
        location: LocationId,
        sku: SkuId,
        batch: BatchId,
    ) -> AppResult<i64> {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(quantity), 0)::bigint FROM stock_balances
             WHERE organization_id = $1 AND location_id = $2 AND sku_id = $3 AND batch_id = $4
               AND bucket = 'available'",
        )
        .bind(org.as_uuid())
        .bind(location.as_uuid())
        .bind(sku.as_uuid())
        .bind(batch.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    async fn handling_unit(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> AppResult<Option<HandlingUnit>> {
        let Some(u) = sqlx::query(
            "SELECT id, branch_id, sscc, kind, status, location_id FROM handling_units
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        else {
            return Ok(None);
        };
        let lines = sqlx::query(
            "SELECT o.sku_id, o.unit_code, c.lot_number, c.quantity,
                    (SELECT bt.id FROM batches bt
                     WHERE bt.organization_id = $1 AND bt.sku_id = o.sku_id
                       AND batch_lot_key(bt.lot_number) = batch_lot_key(c.lot_number)
                     LIMIT 1) AS batch_id
             FROM handling_unit_contents c
             JOIN purchase_order_lines o
               ON o.purchase_order_id = c.purchase_order_id AND o.line_no = c.order_line_no
             WHERE c.handling_unit_id = $2 ORDER BY c.line_no",
        )
        .bind(org.as_uuid())
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(UnitLine {
                sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
                unit_code: r.try_get("unit_code").map_err(db)?,
                batch_id: r
                    .try_get::<Option<Uuid>, _>("batch_id")
                    .map_err(db)?
                    .map(BatchId::from_uuid),
                lot_number: r.try_get("lot_number").map_err(db)?,
                quantity: r.try_get("quantity").map_err(db)?,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
        Ok(Some(HandlingUnit {
            id,
            branch_id: BranchId::from_uuid(u.try_get("branch_id").map_err(db)?),
            sscc: u.try_get("sscc").map_err(db)?,
            kind: u.try_get("kind").map_err(db)?,
            status: u.try_get("status").map_err(db)?,
            location_id: u
                .try_get::<Option<Uuid>, _>("location_id")
                .map_err(db)?
                .map(LocationId::from_uuid),
            lines,
        }))
    }

    async fn put_away(&self, meta: &CommandMeta, plan: &PutAwayPlan) -> AppResult<PutAwayDone> {
        const SCOPE: &str = "warehouse.put_away";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let by = user(meta)?;
        let mut unit = None;
        if let Some(id) = plan.handling_unit {
            // The pallet is where the put-away says, and moves once.
            let row: Option<(String, String, String, Option<Uuid>)> = sqlx::query_as(
                "SELECT sscc, kind, status, location_id FROM handling_units
                 WHERE organization_id = $1 AND id = $2 FOR UPDATE",
            )
            .bind(org.as_uuid())
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            let (sscc, kind, status, at) = row.ok_or(AppError::NotFound("pallet or case"))?;
            if status != "received" || at != Some(plan.from.as_uuid()) {
                return Err(AppError::Precondition {
                    code: "UNIT_NOT_HERE",
                    message: format!("{sscc} is not at this location"),
                });
            }
            unit = Some(UnitRef { id, sscc, kind });
        }
        let posting = NewPosting {
            site: plan.site,
            kind: PostingKind::BinMove,
            source: PostingSource {
                kind: PUT_AWAY_SOURCE.into(),
                id: plan.id,
            },
            reason: None,
            lines: plan.lines.clone(),
        };
        let posted = post_in(&mut tx, meta, by, &posting).await?;
        if let Some(u) = &unit {
            sqlx::query(
                "UPDATE handling_units SET location_id = $2, version = version + 1,
                     updated_at = now()
                 WHERE id = $1",
            )
            .bind(u.id)
            .bind(plan.to.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        let ends: Vec<(Uuid, String, String)> =
            sqlx::query_as("SELECT id, code, zone_type FROM locations WHERE id = ANY($1)")
                .bind(vec![plan.from.as_uuid(), plan.to.as_uuid()])
                .fetch_all(&mut *tx)
                .await
                .map_err(db)?;
        let end = |id: LocationId| {
            ends.iter()
                .find(|e| e.0 == id.as_uuid())
                .cloned()
                .ok_or_else(|| AppError::internal("put-away location vanished"))
        };
        let (from, to) = (end(plan.from)?, end(plan.to)?);
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "warehouse.put_away",
                object_type: "location",
                object_id: Some(plan.to.as_uuid()),
                reason: None,
                changes: json!({
                    "posting_id": posted.id.as_uuid(), "from": from.1, "to": to.1,
                    "handling_unit": unit.as_ref().map(|u| &u.sscc),
                }),
            },
        )
        .await?;
        let out = PutAwayDone {
            id: plan.id,
            posting_id: posted.id.as_uuid(),
            from_code: from.1,
            to_code: to.1,
            to_zone_type: ZoneType::from_str(&to.2)
                .map_err(|_| AppError::internal("unknown zone type"))?,
            handling_unit: unit,
        };
        complete(&mut tx, meta, SCOPE, &out).await?;
        commit_ledger(tx).await?;
        Ok(out)
    }

    async fn pick_bin_settings(
        &self,
        org: OrganizationId,
        site: BranchId,
    ) -> AppResult<Vec<PickBinSetting>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        setting_in(&mut conn, org, "st.branch_id = $2", site.as_uuid()).await
    }

    async fn set_pick_bin(
        &self,
        meta: &CommandMeta,
        input: &SetPickBin,
    ) -> AppResult<PickBinSetting> {
        const SCOPE: &str = "warehouse.pick_bin.set";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let by = user(meta)?;
        let before: Option<(Uuid, i64, i64, i32)> = sqlx::query_as(
            "SELECT sku_id, min_units, max_units, version FROM pick_bin_settings
             WHERE organization_id = $1 AND location_id = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(input.location.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        match (&before, input.expected_version) {
            (Some(b), Some(v)) => check_version(b.3, v)?,
            (Some(_), None) | (None, Some(_)) => return Err(AppError::VersionConflict),
            (None, None) => {}
        }
        sqlx::query(
            "INSERT INTO pick_bin_settings (organization_id, branch_id, location_id, sku_id,
                 min_units, max_units, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (organization_id, location_id) DO UPDATE
                 SET sku_id = EXCLUDED.sku_id, min_units = EXCLUDED.min_units,
                     max_units = EXCLUDED.max_units, updated_by = EXCLUDED.updated_by,
                     updated_at = now(), version = pick_bin_settings.version + 1",
        )
        .bind(org.as_uuid())
        .bind(input.site.as_uuid())
        .bind(input.location.as_uuid())
        .bind(input.sku.as_uuid())
        .bind(input.min_units)
        .bind(input.max_units)
        .bind(by.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(setting_error)?;
        // A different SKU makes an open refill for the old one pointless.
        if before.as_ref().is_some_and(|b| b.0 != input.sku.as_uuid()) {
            sqlx::query(
                "UPDATE warehouse_tasks SET status = 'cancelled', cancelled_by = $2,
                     cancel_reason = 'The bin now holds another product',
                     version = version + 1
                 WHERE to_location_id = $1 AND kind = 'refill' AND status = 'open'",
            )
            .bind(input.location.as_uuid())
            .bind(by.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        raise_refill(&mut tx, org, input.location).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "warehouse.pick_bin.set",
                object_type: "location",
                object_id: Some(input.location.as_uuid()),
                reason: None,
                changes: json!({
                    "before": before.map(|b| json!({"sku_id": b.0, "min_units": b.1,
                                                     "max_units": b.2})),
                    "after": {"sku_id": input.sku.as_uuid(), "min_units": input.min_units,
                              "max_units": input.max_units},
                }),
            },
        )
        .await?;
        let out = setting_in(
            &mut tx,
            org,
            "st.location_id = $2",
            input.location.as_uuid(),
        )
        .await?
        .pop()
        .ok_or_else(|| AppError::internal("pick bin setting vanished"))?;
        complete(&mut tx, meta, SCOPE, &out).await?;
        tx.commit().await.map_err(setting_error)?;
        Ok(out)
    }

    async fn tasks(
        &self,
        org: OrganizationId,
        site: BranchId,
        open_only: bool,
    ) -> AppResult<Vec<WarehouseTask>> {
        let filter = if open_only {
            "AND t.status IN ('open', 'in_lift') ORDER BY t.created_at"
        } else {
            "ORDER BY t.created_at DESC LIMIT 200"
        };
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{TASK_SELECT} AND t.branch_id = $2 {filter}"
        )))
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(task_row)
        .collect()
    }

    async fn task(&self, org: OrganizationId, id: Uuid) -> AppResult<Option<WarehouseTask>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        task_in(&mut conn, org, id).await
    }

    async fn refill_sources(
        &self,
        org: OrganizationId,
        site: BranchId,
        sku: SkuId,
        pick_bin: LocationId,
    ) -> AppResult<Vec<RefillSource>> {
        // Released stock on storage and staging bins (not the lift, lanes or packing), not
        // reserved for an order; earliest expiry first.
        let rows = sqlx::query(
            "SELECT b.location_id, l.code AS location_code, b.batch_id, bt.lot_number,
                    bt.expires_on, b.quantity
             FROM stock_balances b
             JOIN locations l ON l.id = b.location_id
             JOIN batches bt ON bt.id = b.batch_id
             WHERE b.organization_id = $1 AND b.branch_id = $2 AND b.sku_id = $3
               AND b.location_id <> $4 AND b.bucket = 'available' AND b.quantity > 0
               AND l.active
               AND l.zone_type IN ('bulk', 'pick', 'controlled', 'cold', 'staging', 'unsorted')
               AND NOT batch_expired(b.batch_id, b.branch_id)
             ORDER BY bt.expires_on, l.pick_sequence NULLS LAST, l.code",
        )
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .bind(sku.as_uuid())
        .bind(pick_bin.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(RefillSource {
                    location_id: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
                    location_code: r.try_get("location_code").map_err(db)?,
                    batch_id: BatchId::from_uuid(r.try_get("batch_id").map_err(db)?),
                    lot_number: r.try_get("lot_number").map_err(db)?,
                    expires_on: r.try_get("expires_on").map_err(db)?,
                    quantity: r.try_get("quantity").map_err(db)?,
                })
            })
            .collect()
    }

    async fn lift_of(&self, org: OrganizationId, site: BranchId) -> AppResult<Option<LocationId>> {
        let id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM locations
             WHERE organization_id = $1 AND branch_id = $2 AND zone_type = 'transfer'
               AND zone_code IS NOT NULL AND active
             ORDER BY code LIMIT 1",
        )
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        Ok(id.map(LocationId::from_uuid))
    }

    async fn take_refill(&self, meta: &CommandMeta, take: &RefillTake) -> AppResult<WarehouseTask> {
        const SCOPE: &str = "warehouse.refill.take";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let by = user(meta)?;
        let (status, _) = lock_task(&mut tx, org, take.task, take.expected_version).await?;
        if status != "open" {
            return Err(AppError::Precondition {
                code: "TASK_NOT_OPEN",
                message: format!("this task is {status}"),
            });
        }
        let into = take.lift.unwrap_or(take.to);
        let posting = bin_move(
            take.site,
            REFILL_SOURCE,
            Uuid::new_v4(),
            take.sku,
            take.batch,
            take.from,
            into,
            take.quantity,
            &take.unit,
        )?;
        let posted = post_in(&mut tx, meta, by, &posting).await?;
        let straight = take.lift.is_none();
        sqlx::query(
            "UPDATE warehouse_tasks
             SET status = CASE WHEN $3 THEN 'done' ELSE 'in_lift' END,
                 from_location_id = $4, lift_location_id = $5, batch_id = $6,
                 moved_quantity = $7, lot_reason = $8, take_posting_id = $9,
                 taken_by = $2, taken_at = now(),
                 place_posting_id = CASE WHEN $3 THEN $9 END,
                 done_by = CASE WHEN $3 THEN $2 END, done_at = CASE WHEN $3 THEN now() END,
                 version = version + 1
             WHERE id = $1",
        )
        .bind(take.task)
        .bind(by.as_uuid())
        .bind(straight)
        .bind(take.from.as_uuid())
        .bind(take.lift.map(|l| l.as_uuid()))
        .bind(take.batch.as_uuid())
        .bind(take.quantity)
        .bind(take.lot_reason.as_deref())
        .bind(posted.id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        if straight {
            raise_refill(&mut tx, org, take.to).await?;
        }
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "warehouse.refill.take",
                object_type: "warehouse_task",
                object_id: Some(take.task),
                reason: take.lot_reason.as_deref(),
                changes: json!({
                    "posting_id": posted.id.as_uuid(), "from": take.from.as_uuid(),
                    "via_lift": take.lift.map(|l| l.as_uuid()), "batch_id": take.batch.as_uuid(),
                    "quantity": take.quantity, "done": straight,
                }),
            },
        )
        .await?;
        let out = task_in(&mut tx, org, take.task)
            .await?
            .ok_or_else(|| AppError::internal("task vanished"))?;
        complete(&mut tx, meta, SCOPE, &out).await?;
        commit_ledger(tx).await?;
        Ok(out)
    }

    async fn place_refill(
        &self,
        meta: &CommandMeta,
        task: Uuid,
        expected_version: i32,
    ) -> AppResult<WarehouseTask> {
        const SCOPE: &str = "warehouse.refill.place";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let by = user(meta)?;
        let (status, _) = lock_task(&mut tx, org, task, expected_version).await?;
        if status != "in_lift" {
            return Err(AppError::Precondition {
                code: "TASK_NOT_IN_LIFT",
                message: "only a refill waiting in the lift is placed".into(),
            });
        }
        let t = task_in(&mut tx, org, task)
            .await?
            .ok_or(AppError::NotFound("task"))?;
        let lift: Uuid =
            sqlx::query_scalar("SELECT lift_location_id FROM warehouse_tasks WHERE id = $1")
                .bind(task)
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
        let (Some(batch), Some(quantity)) = (t.batch_id, t.moved_quantity) else {
            return Err(AppError::internal("a refill in the lift has its lot"));
        };
        let posting = bin_move(
            t.branch_id,
            REFILL_SOURCE,
            Uuid::new_v4(),
            t.sku_id,
            batch,
            LocationId::from_uuid(lift),
            t.to_location_id,
            quantity,
            &t.base_unit,
        )?;
        let posted = post_in(&mut tx, meta, by, &posting).await?;
        sqlx::query(
            "UPDATE warehouse_tasks SET status = 'done', place_posting_id = $3, done_by = $2,
                 done_at = now(), version = version + 1
             WHERE id = $1",
        )
        .bind(task)
        .bind(by.as_uuid())
        .bind(posted.id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        raise_refill(&mut tx, org, t.to_location_id).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "warehouse.refill.place",
                object_type: "warehouse_task",
                object_id: Some(task),
                reason: None,
                changes: json!({"posting_id": posted.id.as_uuid(), "quantity": quantity}),
            },
        )
        .await?;
        let out = task_in(&mut tx, org, task)
            .await?
            .ok_or_else(|| AppError::internal("task vanished"))?;
        complete(&mut tx, meta, SCOPE, &out).await?;
        commit_ledger(tx).await?;
        Ok(out)
    }

    async fn cancel_task(
        &self,
        meta: &CommandMeta,
        task: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<WarehouseTask> {
        const SCOPE: &str = "warehouse.task.cancel";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let by = user(meta)?;
        let (status, _) = lock_task(&mut tx, org, task, expected_version).await?;
        if status != "open" {
            return Err(AppError::Precondition {
                code: "TASK_NOT_OPEN",
                message: format!("this task is {status}"),
            });
        }
        sqlx::query(
            "UPDATE warehouse_tasks SET status = 'cancelled', cancelled_by = $2,
                 cancel_reason = $3, version = version + 1
             WHERE id = $1",
        )
        .bind(task)
        .bind(by.as_uuid())
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "warehouse.task.cancel",
                object_type: "warehouse_task",
                object_id: Some(task),
                reason: Some(reason),
                changes: json!({}),
            },
        )
        .await?;
        let out = task_in(&mut tx, org, task)
            .await?
            .ok_or_else(|| AppError::internal("task vanished"))?;
        complete(&mut tx, meta, SCOPE, &out).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }
}
