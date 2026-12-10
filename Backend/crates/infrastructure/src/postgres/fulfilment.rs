//! Pick lists (plan `sales-delivery` phase 1, ADR 0016).
//!
//! A pick list holds the reserved lines of confirmed orders at one site. Recording a line's
//! pick, in one transaction: lock the list, then the order, then the SKU's stock; consume the
//! line's reservations where the picker took a held batch; release what the line still held;
//! post `sales_pick` from the shelf into the site's dispatch staging location (the ledger
//! refuses to take stock claimed by another order); settle the order line: picked, and what
//! is short backordered or cancelled as the line says (G2).

use std::collections::BTreeMap;

use medina_application::context::CommandMeta;
use medina_application::ports::fulfilment::{
    FulfilmentStore, NewPickList, PickBatch, PickInput, PickLine, PickList, PickListFilter,
    PickListSummary,
};
use medina_application::ports::reservations::ReservationSource;
use medina_application::{AppError, AppResult};
use medina_domain::inventory::{PostingKind, StockBucket};
use medina_domain::sales::fulfilment::{
    PickLineStatus, PickListStatus, ShortReason, settle_pick, split_after_pick, swap_needs_reason,
};
use medina_domain::sales::orders::{OrderStatus, ShortAction};
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, OrganizationId, PickLineId, PickListId, PostingId, SalesOrderId,
    SkuId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::inventory::commit_ledger;
use super::reservations::{consume_in, lock_stock, release_in};
use super::support::{AuditEntry, Claim, audit_meta, check_version, claim, complete, db};
use super::transfers::post;

/// The reservation source of an order (as sales orders write it).
const SALES_ORDER_SOURCE: &str = "sales_order";
/// The ledger source of one picked line.
const PICK_SOURCE: &str = "pick_list_line";

/// `PL-00042`.
pub(crate) fn pick_list_code(number: i32) -> String {
    format!("PL-{number:05}")
}

fn order_code(number: i32) -> String {
    format!("SO-{number:05}")
}

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("picking is recorded by a signed-in person".into()))
}

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse::<T>().map_err(AppError::internal)
}

fn order_source(order: SalesOrderId) -> ReservationSource {
    ReservationSource {
        kind: SALES_ORDER_SOURCE.into(),
        id: order.as_uuid(),
    }
}

fn batch_row(r: &PgRow) -> AppResult<PickBatch> {
    Ok(PickBatch {
        location_id: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
        location_code: r.try_get("location_code").map_err(db)?,
        batch_id: BatchId::from_uuid(r.try_get("batch_id").map_err(db)?),
        lot_number: r.try_get("lot_number").map_err(db)?,
        expires_on: r.try_get("expires_on").map_err(db)?,
        base_quantity: r.try_get("base_quantity").map_err(db)?,
    })
}

/// The site's dispatch staging location, made on first use (`{BRANCH}.DISPATCH`).
pub(crate) async fn dispatch_location(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
) -> AppResult<LocationId> {
    const FIND: &str = "SELECT id FROM locations
         WHERE organization_id = $1 AND branch_id = $2 AND location_type = 'dispatch'";
    let found: Option<Uuid> = sqlx::query_scalar(FIND)
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
    if let Some(id) = found {
        return Ok(LocationId::from_uuid(id));
    }
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
         SELECT $1, $2, b.id, upper(b.code) || '.DISPATCH', 'Dispatch staging', 'dispatch'
         FROM branches b WHERE b.organization_id = $2 AND b.id = $3
         ON CONFLICT DO NOTHING",
    )
    .bind(LocationId::new().as_uuid())
    .bind(org.as_uuid())
    .bind(site.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    sqlx::query_scalar(FIND)
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .map(LocationId::from_uuid)
        .ok_or_else(|| AppError::internal("the site has no dispatch location and none was made"))
}

/// What a pending line holds now, earliest expiry first.
pub(crate) async fn held(
    conn: &mut PgConnection,
    org: OrganizationId,
    order: SalesOrderId,
    line: i32,
) -> AppResult<Vec<PickBatch>> {
    sqlx::query(
        "SELECT r.location_id, l.code AS location_code, r.batch_id, b.lot_number, b.expires_on,
                (r.base_quantity - r.consumed_quantity)::bigint AS base_quantity
         FROM stock_reservations r
         JOIN locations l ON l.id = r.location_id
         JOIN batches b ON b.id = r.batch_id
         WHERE r.organization_id = $1 AND r.source_kind = 'sales_order' AND r.source_id = $2
           AND r.source_line = $3 AND r.status = 'active'
         ORDER BY b.expires_on, l.code, r.location_id, r.batch_id",
    )
    .bind(org.as_uuid())
    .bind(order.as_uuid())
    .bind(line)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(batch_row)
    .collect()
}

/// What a picked line took from the shelf, from its posting.
async fn picked(conn: &mut PgConnection, posting: PostingId) -> AppResult<Vec<PickBatch>> {
    sqlx::query(
        "SELECT e.location_id, l.code AS location_code, e.batch_id, b.lot_number, b.expires_on,
                (-e.quantity)::bigint AS base_quantity
         FROM inventory_entries e
         JOIN locations l ON l.id = e.location_id
         JOIN batches b ON b.id = e.batch_id
         WHERE e.posting_id = $1 AND e.quantity < 0
         ORDER BY b.expires_on, l.code, e.location_id, e.batch_id",
    )
    .bind(posting.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(batch_row)
    .collect()
}

const LIST_COLUMNS: &str = "id, number, site_id, status::text AS status, created_by, created_at, \
     completed_at, version";

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PickListId,
    lock: bool,
) -> AppResult<Option<PickList>> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {LIST_COLUMNS} FROM pick_lists WHERE organization_id = $1 AND id = $2{}",
        if lock { " FOR UPDATE" } else { "" }
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let status: String = row.try_get("status").map_err(db)?;
    let rows = sqlx::query(
        "SELECT pl.id, pl.line_no, pl.order_id, o.number AS order_number, o.customer_name,
                pl.order_line_no, pl.sku_id, ol.unit_code, pl.per_unit,
                ol.if_short::text AS if_short, pl.quantity, pl.status::text AS status,
                pl.picked_quantity, pl.short_quantity, pl.short_reason::text AS short_reason,
                pl.short_note, pl.swap_reason, pl.posting_id, pl.picked_by, pl.picked_at
         FROM pick_list_lines pl
         JOIN sales_orders o ON o.id = pl.order_id
         JOIN sales_order_lines ol ON ol.order_id = pl.order_id AND ol.line_no = pl.order_line_no
         WHERE pl.pick_list_id = $1
         ORDER BY pl.line_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut lines = Vec::with_capacity(rows.len());
    for r in &rows {
        let order = SalesOrderId::from_uuid(r.try_get("order_id").map_err(db)?);
        let order_line_no: i32 = r.try_get("order_line_no").map_err(db)?;
        let status: PickLineStatus = stored(&r.try_get::<String, _>("status").map_err(db)?)?;
        let posting = r
            .try_get::<Option<Uuid>, _>("posting_id")
            .map_err(db)?
            .map(PostingId::from_uuid);
        let suggested = if status == PickLineStatus::Pending {
            held(&mut *conn, org, order, order_line_no).await?
        } else {
            Vec::new()
        };
        let picked = match posting {
            Some(p) => picked(&mut *conn, p).await?,
            None => Vec::new(),
        };
        lines.push(PickLine {
            id: PickLineId::from_uuid(r.try_get("id").map_err(db)?),
            line_no: r.try_get("line_no").map_err(db)?,
            order_id: order,
            order_number: r.try_get("order_number").map_err(db)?,
            customer_name: r.try_get("customer_name").map_err(db)?,
            order_line_no,
            sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
            unit_code: r.try_get("unit_code").map_err(db)?,
            per_unit: r.try_get("per_unit").map_err(db)?,
            if_short: stored(&r.try_get::<String, _>("if_short").map_err(db)?)?,
            quantity: r.try_get("quantity").map_err(db)?,
            status,
            picked_quantity: r.try_get("picked_quantity").map_err(db)?,
            short_quantity: r.try_get("short_quantity").map_err(db)?,
            short_reason: r
                .try_get::<Option<String>, _>("short_reason")
                .map_err(db)?
                .map(|s| stored::<ShortReason>(&s))
                .transpose()?,
            short_note: r.try_get("short_note").map_err(db)?,
            swap_reason: r.try_get("swap_reason").map_err(db)?,
            posting_id: posting,
            picked_by: r
                .try_get::<Option<Uuid>, _>("picked_by")
                .map_err(db)?
                .map(UserId::from_uuid),
            picked_at: r.try_get("picked_at").map_err(db)?,
            suggested,
            picked,
        });
    }
    Ok(Some(PickList {
        id,
        number: row.try_get("number").map_err(db)?,
        site_id: BranchId::from_uuid(row.try_get("site_id").map_err(db)?),
        status: stored(&status)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        completed_at: row.try_get("completed_at").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
        lines,
    }))
}

async fn reload(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PickListId,
) -> AppResult<PickList> {
    load(conn, org, id, false)
        .await?
        .ok_or_else(|| AppError::internal("a pick list vanished"))
}

/// An order line to pick when a list is made.
struct Candidate {
    order: SalesOrderId,
    order_number: i32,
    line_no: i32,
    sku: SkuId,
    per_unit: i64,
    reserved: i64,
    first_location: String,
}

impl FulfilmentStore for PgDirectory {
    async fn create_pick_list(
        &self,
        meta: &CommandMeta,
        list: &NewPickList,
    ) -> AppResult<PickList> {
        const SCOPE: &str = "sales.pick_lists.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        // Orders in id order, so two lists made at once never wait on each other in a circle.
        let mut ids: Vec<Uuid> = list.orders.iter().map(|o| o.as_uuid()).collect();
        ids.sort_unstable();
        let orders = sqlx::query(
            "SELECT id, number, site_id, status::text AS status FROM sales_orders
             WHERE organization_id = $1 AND id = ANY($2)
             ORDER BY id FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        if orders.len() != ids.len() {
            return Err(AppError::NotFound("sales order"));
        }
        let mut candidates = Vec::new();
        for o in &orders {
            let id = SalesOrderId::from_uuid(o.try_get("id").map_err(db)?);
            let number: i32 = o.try_get("number").map_err(db)?;
            let site = BranchId::from_uuid(o.try_get("site_id").map_err(db)?);
            let status: OrderStatus = stored(&o.try_get::<String, _>("status").map_err(db)?)?;
            if site != list.site {
                return Err(AppError::field(
                    "order_ids",
                    format!("{} sells from another site", order_code(number)),
                ));
            }
            if !matches!(
                status,
                OrderStatus::Confirmed
                    | OrderStatus::Picking
                    | OrderStatus::Packed
                    | OrderStatus::Dispatched
                    | OrderStatus::PartlyDelivered
            ) {
                return Err(AppError::InvalidState(format!(
                    "{} is {}; only confirmed orders are picked",
                    order_code(number),
                    status.as_str().replace('_', " ")
                )));
            }
            let lines = sqlx::query(
                "SELECT l.line_no, l.sku_id, l.per_unit, l.reserved_quantity,
                        (SELECT min(loc.code) FROM stock_reservations r
                         JOIN locations loc ON loc.id = r.location_id
                         WHERE r.source_kind = 'sales_order' AND r.source_id = l.order_id
                           AND r.source_line = l.line_no AND r.status = 'active') AS first_location
                 FROM sales_order_lines l
                 WHERE l.order_id = $1 AND l.reserved_quantity > 0
                   AND NOT EXISTS (SELECT 1 FROM pick_list_lines pl
                                   WHERE pl.order_id = l.order_id AND pl.order_line_no = l.line_no
                                     AND pl.status = 'pending')
                 ORDER BY l.line_no",
            )
            .bind(id.as_uuid())
            .fetch_all(&mut *tx)
            .await
            .map_err(db)?;
            if lines.is_empty() {
                return Err(AppError::InvalidState(format!(
                    "{} has nothing reserved left to pick",
                    order_code(number)
                )));
            }
            for l in &lines {
                candidates.push(Candidate {
                    order: id,
                    order_number: number,
                    line_no: l.try_get("line_no").map_err(db)?,
                    sku: SkuId::from_uuid(l.try_get("sku_id").map_err(db)?),
                    per_unit: l.try_get("per_unit").map_err(db)?,
                    reserved: l.try_get("reserved_quantity").map_err(db)?,
                    first_location: l
                        .try_get::<Option<String>, _>("first_location")
                        .map_err(db)?
                        .unwrap_or_default(),
                });
            }
        }
        // Walk order: by the shelf of the first batch to take, then order and line.
        candidates.sort_by(|a, b| {
            (&a.first_location, a.order_number, a.line_no).cmp(&(
                &b.first_location,
                b.order_number,
                b.line_no,
            ))
        });

        let number: i32 = sqlx::query_scalar(
            "INSERT INTO pick_list_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = pick_list_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = PickListId::new();
        sqlx::query(
            "INSERT INTO pick_lists (id, organization_id, number, site_id, created_by)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(number)
        .bind(list.site.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        for (i, c) in candidates.iter().enumerate() {
            sqlx::query(
                "INSERT INTO pick_list_lines (id, pick_list_id, line_no, organization_id,
                     order_id, order_line_no, sku_id, per_unit, quantity)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(PickLineId::new().as_uuid())
            .bind(id.as_uuid())
            .bind(i32::try_from(i + 1).map_err(AppError::internal)?)
            .bind(org.as_uuid())
            .bind(c.order.as_uuid())
            .bind(c.line_no)
            .bind(c.sku.as_uuid())
            .bind(c.per_unit)
            .bind(c.reserved)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        sqlx::query(
            "UPDATE sales_orders SET status = sales_order_progress(id), updated_by = $3,
                 updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = ANY($2)",
        )
        .bind(org.as_uuid())
        .bind(&ids)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let made = reload(&mut tx, org, id).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "sales.pick_list.created",
                object_type: "pick_list",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({
                    "number": pick_list_code(number),
                    "site_id": list.site,
                    "orders": orders.iter().map(|o| o.try_get::<Uuid, _>("id").ok()).collect::<Vec<_>>(),
                    "lines": made.lines.iter().map(|l| json!({
                        "line_no": l.line_no, "order_id": l.order_id,
                        "order_line_no": l.order_line_no, "quantity": l.quantity,
                    })).collect::<Vec<_>>(),
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &made).await?;
        tx.commit().await.map_err(db)?;
        Ok(made)
    }

    async fn pick_list(
        &self,
        organization: OrganizationId,
        id: PickListId,
    ) -> AppResult<Option<PickList>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id, false).await
    }

    async fn pick_lists(
        &self,
        organization: OrganizationId,
        filter: &PickListFilter,
    ) -> AppResult<Vec<PickListSummary>> {
        let rows = sqlx::query(
            "SELECT p.id, p.number, p.site_id, p.status::text AS status, p.created_by,
                    p.created_at,
                    count(DISTINCT pl.order_id) AS order_count, count(pl.id) AS line_count,
                    count(pl.id) FILTER (WHERE pl.status = 'pending') AS pending_count
             FROM pick_lists p
             LEFT JOIN pick_list_lines pl ON pl.pick_list_id = p.id
             WHERE p.organization_id = $1
               AND ($2::pick_list_status IS NULL OR p.status = $2::pick_list_status)
               AND ($3::uuid IS NULL OR p.site_id = $3)
               AND ($4::uuid[] IS NULL OR p.site_id = ANY($4))
             GROUP BY p.id
             ORDER BY p.number DESC
             LIMIT $5",
        )
        .bind(organization.as_uuid())
        .bind(filter.status.map(PickListStatus::as_str))
        .bind(filter.site.map(|s| s.as_uuid()))
        .bind(
            filter
                .sites
                .as_ref()
                .map(|s| s.iter().map(|b| b.as_uuid()).collect::<Vec<_>>()),
        )
        .bind(filter.limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(PickListSummary {
                    id: PickListId::from_uuid(r.try_get("id").map_err(db)?),
                    number: r.try_get("number").map_err(db)?,
                    site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
                    status: stored(&r.try_get::<String, _>("status").map_err(db)?)?,
                    created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
                    created_at: r.try_get("created_at").map_err(db)?,
                    order_count: r.try_get("order_count").map_err(db)?,
                    line_count: r.try_get("line_count").map_err(db)?,
                    pending_count: r.try_get("pending_count").map_err(db)?,
                })
            })
            .collect()
    }

    #[allow(clippy::too_many_lines)]
    async fn record_pick(
        &self,
        meta: &CommandMeta,
        id: PickListId,
        line_no: i32,
        input: &PickInput,
    ) -> AppResult<PickList> {
        const SCOPE: &str = "sales.pick_lists.pick";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(found) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(found);
        }
        let list = load(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("pick list"))?;
        check_version(list.version, input.expected_version)?;
        let line = list
            .lines
            .iter()
            .find(|l| l.line_no == line_no)
            .ok_or(AppError::NotFound("pick list line"))?
            .clone();
        if line.status != PickLineStatus::Pending {
            return Err(AppError::InvalidState(format!(
                "line {line_no} of {} is already recorded",
                pick_list_code(list.number)
            )));
        }

        // The order line, locked: what it holds now.
        let ol = sqlx::query(
            "SELECT l.reserved_quantity, l.backordered_quantity, l.cancelled_quantity,
                    l.picked_quantity, l.if_short::text AS if_short, l.cancel_reason
             FROM sales_orders o JOIN sales_order_lines l ON l.order_id = o.id
             WHERE o.organization_id = $1 AND o.id = $2 AND l.line_no = $3
             FOR UPDATE OF o, l",
        )
        .bind(org.as_uuid())
        .bind(line.order_id.as_uuid())
        .bind(line.order_line_no)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let reserved: i64 = ol.try_get("reserved_quantity").map_err(db)?;
        let backordered: i64 = ol.try_get("backordered_quantity").map_err(db)?;
        let cancelled: i64 = ol.try_get("cancelled_quantity").map_err(db)?;
        let picked_before: i64 = ol.try_get("picked_quantity").map_err(db)?;
        let if_short: ShortAction = stored(&ol.try_get::<String, _>("if_short").map_err(db)?)?;

        let total: i64 = input.takes.iter().map(|t| t.quantity).sum();
        let outcome = settle_pick(
            line.quantity,
            total,
            if_short,
            input.short_reason,
            input.short_note.as_deref(),
        )
        .map_err(|e| AppError::field(e.field, e.message))?;
        let (r, b, c, p) = split_after_pick(
            reserved,
            backordered,
            cancelled,
            picked_before,
            line.quantity,
            outcome,
        )
        .ok_or_else(|| {
            AppError::InvalidState(format!(
                "line {} of {} no longer holds the {} units on the list",
                line.order_line_no,
                order_code(line.order_number),
                line.quantity
            ))
        })?;

        // Every take: a sellable location of the site, a batch of the SKU.
        let locations: Vec<Uuid> = input
            .takes
            .iter()
            .map(|t| t.location_id.as_uuid())
            .collect();
        let found_locations: BTreeMap<Uuid, (Uuid, bool, bool)> = sqlx::query(
            "SELECT id, branch_id, active,
                    location_type NOT IN ('transit', 'dispatch') AS sellable
             FROM locations WHERE organization_id = $1 AND id = ANY($2)",
        )
        .bind(org.as_uuid())
        .bind(&locations)
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok((
                r.try_get("id").map_err(db)?,
                (
                    r.try_get("branch_id").map_err(db)?,
                    r.try_get("active").map_err(db)?,
                    r.try_get("sellable").map_err(db)?,
                ),
            ))
        })
        .collect::<AppResult<_>>()?;
        let batches: Vec<Uuid> = input.takes.iter().map(|t| t.batch_id.as_uuid()).collect();
        let found_batches: BTreeMap<Uuid, (Uuid, Date)> = sqlx::query(
            "SELECT id, sku_id, expires_on FROM batches WHERE organization_id = $1 AND id = ANY($2)",
        )
        .bind(org.as_uuid())
        .bind(&batches)
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok((
                r.try_get("id").map_err(db)?,
                (r.try_get("sku_id").map_err(db)?, r.try_get("expires_on").map_err(db)?),
            ))
        })
        .collect::<AppResult<_>>()?;
        for (i, t) in input.takes.iter().enumerate() {
            match found_locations.get(&t.location_id.as_uuid()) {
                Some((branch, true, true)) if *branch == list.site_id.as_uuid() => {}
                Some((branch, _, _)) if *branch != list.site_id.as_uuid() => {
                    return Err(AppError::field(
                        format!("picks[{i}].location_id"),
                        "not a location of the pick list's site",
                    ));
                }
                Some(_) => {
                    return Err(AppError::field(
                        format!("picks[{i}].location_id"),
                        "pick from an active store location",
                    ));
                }
                None => {
                    return Err(AppError::field(
                        format!("picks[{i}].location_id"),
                        "no such location",
                    ));
                }
            }
            match found_batches.get(&t.batch_id.as_uuid()) {
                Some((sku, _)) if *sku == line.sku_id.as_uuid() => {}
                Some(_) => {
                    return Err(AppError::field(
                        format!("picks[{i}].batch_id"),
                        "not a batch of this SKU",
                    ));
                }
                None => {
                    return Err(AppError::field(
                        format!("picks[{i}].batch_id"),
                        "no such batch",
                    ));
                }
            }
        }

        // The SKU's stock lock before any reservation or balance row (ADR 0015).
        lock_stock(&mut tx, org, list.site_id, line.sku_id).await?;
        let holding = held(&mut tx, org, line.order_id, line.order_line_no).await?;
        let held_earliest = holding.iter().map(|h| h.expires_on).min();
        let mut open: BTreeMap<(LocationId, BatchId), i64> = BTreeMap::new();
        for h in &holding {
            *open.entry((h.location_id, h.batch_id)).or_default() += h.base_quantity;
        }
        let source = order_source(line.order_id);
        let mut swapped = Vec::new();
        for t in &input.takes {
            let base = t
                .quantity
                .checked_mul(line.per_unit)
                .ok_or_else(|| AppError::field("picks", "is too large"))?;
            let mine = open.get(&(t.location_id, t.batch_id)).copied().unwrap_or(0);
            let consumed = mine.min(base);
            if consumed > 0 {
                consume_in(
                    &mut tx,
                    meta,
                    user,
                    &source,
                    line.order_line_no,
                    t.location_id,
                    t.batch_id,
                    consumed,
                )
                .await?;
            }
            if base > consumed
                && let Some((_, expires)) = found_batches.get(&t.batch_id.as_uuid())
            {
                swapped.push(*expires);
            }
        }
        let swap_reason = input
            .swap_reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if swap_reason.is_none() && swap_needs_reason(held_earliest, &swapped) {
            return Err(AppError::field(
                "swap_reason",
                "say why a batch expiring later than the one held was picked",
            ));
        }
        // What the line still holds goes back: it is picked now, or short.
        let release_reason = format!("Picked on {}", pick_list_code(list.number));
        release_in(
            &mut tx,
            meta,
            user,
            &source,
            Some(line.order_line_no),
            &release_reason,
        )
        .await?;

        let posting = if total > 0 {
            let staging = dispatch_location(&mut tx, org, list.site_id).await?;
            let base_unit: String = sqlx::query_scalar(
                "SELECT base_unit FROM skus WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(line.sku_id.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            let mut entries: BTreeMap<(LocationId, SkuId, BatchId, StockBucket), i64> =
                BTreeMap::new();
            for t in &input.takes {
                let base = t.quantity * line.per_unit;
                *entries
                    .entry((
                        t.location_id,
                        line.sku_id,
                        t.batch_id,
                        StockBucket::Available,
                    ))
                    .or_default() -= base;
                *entries
                    .entry((staging, line.sku_id, t.batch_id, StockBucket::Available))
                    .or_default() += base;
            }
            let units = BTreeMap::from([(line.sku_id, base_unit)]);
            let posted = post(
                &mut tx,
                meta,
                user,
                list.site_id,
                PostingKind::SalesPick,
                (PICK_SOURCE, line.id.as_uuid()),
                None,
                &entries,
                &units,
            )
            .await?;
            for t in &input.takes {
                sqlx::query(
                    "INSERT INTO sales_order_stock
                         (organization_id, order_id, line_no, batch_id, location_id, staged)
                     VALUES ($1, $2, $3, $4, $5, $6)
                     ON CONFLICT (order_id, line_no, batch_id, location_id)
                     DO UPDATE SET staged = sales_order_stock.staged + EXCLUDED.staged",
                )
                .bind(org.as_uuid())
                .bind(line.order_id.as_uuid())
                .bind(line.order_line_no)
                .bind(t.batch_id.as_uuid())
                .bind(t.location_id.as_uuid())
                .bind(t.quantity * line.per_unit)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
            Some(posted.id)
        } else {
            None
        };

        let short_cancel = (outcome.cancelled > 0).then(|| {
            format!(
                "Short at picking ({})",
                input
                    .short_reason
                    .map_or("short", ShortReason::as_str)
                    .replace('_', " ")
            )
        });
        sqlx::query(
            "UPDATE sales_order_lines
             SET reserved_quantity = $3, backordered_quantity = $4, cancelled_quantity = $5,
                 staged_quantity = staged_quantity + ($6 - picked_quantity),
                 picked_quantity = $6,
                 backordered_at = CASE WHEN $4 > backordered_quantity
                                       THEN COALESCE(backordered_at, now())
                                       ELSE backordered_at END,
                 cancel_reason = COALESCE(cancel_reason, $7)
             WHERE order_id = $1 AND line_no = $2",
        )
        .bind(line.order_id.as_uuid())
        .bind(line.order_line_no)
        .bind(r)
        .bind(b)
        .bind(c)
        .bind(p)
        .bind(&short_cancel)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let note = input
            .short_note
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty());
        sqlx::query(
            "UPDATE pick_list_lines
             SET status = $2::pick_line_status, picked_quantity = $3, short_quantity = $4,
                 short_reason = $5::pick_short_reason, short_note = $6, swap_reason = $7,
                 posting_id = $8, picked_by = $9, picked_at = now()
             WHERE id = $1",
        )
        .bind(line.id.as_uuid())
        .bind(outcome.status().as_str())
        .bind(outcome.picked)
        .bind(outcome.short)
        .bind(
            input
                .short_reason
                .filter(|_| outcome.short > 0)
                .map(ShortReason::as_str),
        )
        .bind(note.filter(|_| outcome.short > 0))
        .bind(swap_reason.filter(|_| !swapped.is_empty()))
        .bind(posting.map(|p| p.as_uuid()))
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        // The order's status follows its lines; one left with nothing to send is cancelled.
        super::delivery::set_progress(
            &mut tx,
            line.order_id,
            user,
            short_cancel.as_deref().unwrap_or("Short at picking"),
        )
        .await?;
        let last = list
            .lines
            .iter()
            .all(|l| l.line_no == line_no || l.status != PickLineStatus::Pending);
        sqlx::query(
            "UPDATE pick_lists
             SET status = CASE WHEN $2 THEN 'completed'::pick_list_status ELSE status END,
                 completed_at = CASE WHEN $2 THEN now() ELSE completed_at END,
                 version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(last)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "sales.pick_list.line_picked",
                object_type: "pick_list",
                object_id: Some(id.as_uuid()),
                reason: input
                    .short_reason
                    .filter(|_| outcome.short > 0)
                    .map(ShortReason::as_str),
                changes: json!({
                    "line_no": line_no,
                    "order_id": line.order_id,
                    "order_line_no": line.order_line_no,
                    "asked": line.quantity,
                    "picked": outcome.picked,
                    "short": outcome.short,
                    "backordered": outcome.backordered,
                    "cancelled": outcome.cancelled,
                    "short_note": note,
                    "swap_reason": swap_reason,
                    "posting_id": posting,
                    "takes": input.takes.iter().map(|t| json!({
                        "location_id": t.location_id, "batch_id": t.batch_id,
                        "quantity": t.quantity,
                    })).collect::<Vec<_>>(),
                    "completed": last,
                }),
            },
        )
        .await?;
        let after = reload(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        commit_ledger(tx).await?;
        Ok(after)
    }
}
