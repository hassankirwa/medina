//! Sales orders store (plan `sales-orders`, phase 2).
//!
//! Each command is one transaction: claim the idempotency key, lock the order, check its version
//! and status, write, audit, store the result. Locks are always taken in the same order: the
//! order row, then the customer's credit lock (confirmation), then the stock locks in SKU order
//! (`reservations::lock_and_free`, then `reserve_in`), so two confirmations can never both take
//! the last units, nor both pass the credit limit.

use std::collections::BTreeSet;

use medina_application::context::CommandMeta;
use medina_application::error::FieldError;
use medina_application::ports::reservations::{
    ReservationSource, ReserveLine, ReserveRequest, SALES_ORDER_SOURCE,
};
use medina_application::ports::sales_orders::{
    BackorderFilter, BackorderRow, CancelInput, ConfirmPlan, DeliveryChange, DeliverySnapshot,
    DraftLine, DraftOrder, ExceptionDecisionInput, NewAttachment, OrderAttachment, OrderCall,
    OrderCommand, OrderEvent, OrderException, OrderFilter, OrderLine, ReservedBatch, SalesOrder,
    SalesOrderStore, SalesOrderSummary,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::bill::cents;
use medina_domain::inventory::reservations::ReservationHold;
use medina_domain::sales::credit;
use medina_domain::sales::orders::{
    self as rules, ExceptionDecision, ExceptionKind, ExceptionStatus, OrderStatus, order_code,
};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CallId, CallbackId, CustomerId, DeliveryRouteId, OrderExceptionId, OrganizationId,
    SalesOrderAttachmentId, SalesOrderId, SkuId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use super::PgDirectory;
use super::reservations::{extend_in, lock_and_free, release_in, reserve_in};
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db, peek,
};

const ORDER_COLUMNS: &str = "id, number, customer_id, site_id, channel::text AS channel, \
     source_reference, fulfilment::text AS fulfilment, delivery_label, delivery_address, \
     delivery_town, delivery_route_id, requested_delivery_on, note, status::text AS status, \
     makers, created_by, created_at, updated_by, updated_at, confirmed_by, confirmed_at, \
     customer_code, customer_name, price_level::text AS price_level, hold_expires_at, \
     approved_at, cancelled_by, cancelled_at, cancel_reason, version, received_by, \
     salesperson_id, customer_po, source_subject, \
     (hold_expires_at IS NOT NULL AND hold_expires_at <= clock_timestamp()) AS hold_over";

const LINE_COLUMNS: &str = "line_no, sku_id, unit_code, per_unit, quantity, \
     if_short::text AS if_short, override_price::text AS override_price, override_reason, \
     unit_price::text AS unit_price, price_source, list_price::text AS list_price, below_minimum, \
     reserved_quantity, backordered_quantity, cancelled_quantity, picked_quantity, \
     staged_quantity, packed_quantity, in_transit_quantity, delivered_quantity, cancel_reason, \
     backordered_at";

const EXCEPTION_COLUMNS: &str = "id, number, kind::text AS kind, line_no, reason, detail, \
     status::text AS status, requested_by, requested_at, decided_by, decided_at, comment";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("orders are made by a signed-in person".into()))
}

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse()
        .map_err(|e| AppError::internal(format!("stored order data is invalid: {e}")))
}

fn opt_decimal(row: &PgRow, column: &str) -> AppResult<Option<Decimal>> {
    let text: Option<String> = row.try_get(column).map_err(db)?;
    text.as_deref()
        .map(|t| Decimal::from_str_exact(t).map_err(AppError::internal))
        .transpose()
}

/// Errors the database raises for order rules, as callers should see them.
fn order_error(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, name)) if name == "sales_order_exceptions_four_eyes" => AppError::SelfApproval,
        Some((_, name)) if name == "sales_order_lines_one_per_unit" => AppError::field(
            "lines",
            "repeats a SKU and unit: add the quantities on one line",
        ),
        Some((_, name)) if name == "sales_order_lines_split" => {
            AppError::internal("an order line's split passed its quantity")
        }
        _ => super::reservations::reservation_error(e),
    }
}

fn order_row(row: &PgRow) -> AppResult<SalesOrder> {
    let user = |c: &str| -> AppResult<Option<UserId>> {
        Ok(row
            .try_get::<Option<Uuid>, _>(c)
            .map_err(db)?
            .map(UserId::from_uuid))
    };
    let channel: String = row.try_get("channel").map_err(db)?;
    let fulfilment: String = row.try_get("fulfilment").map_err(db)?;
    let status: String = row.try_get("status").map_err(db)?;
    let level: Option<String> = row.try_get("price_level").map_err(db)?;
    let address: Option<String> = row.try_get("delivery_address").map_err(db)?;
    let delivery = match address {
        Some(address) => Some(DeliverySnapshot {
            label: row
                .try_get::<Option<String>, _>("delivery_label")
                .map_err(db)?
                .unwrap_or_default(),
            address,
            town: row.try_get("delivery_town").map_err(db)?,
            route_id: row
                .try_get::<Option<Uuid>, _>("delivery_route_id")
                .map_err(db)?
                .map(DeliveryRouteId::from_uuid),
        }),
        None => None,
    };
    let makers: Vec<Uuid> = row.try_get("makers").map_err(db)?;
    Ok(SalesOrder {
        id: SalesOrderId::from_uuid(row.try_get("id").map_err(db)?),
        number: row.try_get("number").map_err(db)?,
        customer_id: CustomerId::from_uuid(row.try_get("customer_id").map_err(db)?),
        site_id: BranchId::from_uuid(row.try_get("site_id").map_err(db)?),
        channel: stored(&channel)?,
        source_reference: row.try_get("source_reference").map_err(db)?,
        received_by: user("received_by")?,
        salesperson_id: user("salesperson_id")?,
        customer_po: row.try_get("customer_po").map_err(db)?,
        source_subject: row.try_get("source_subject").map_err(db)?,
        fulfilment: stored(&fulfilment)?,
        delivery,
        requested_delivery_on: row.try_get("requested_delivery_on").map_err(db)?,
        note: row.try_get("note").map_err(db)?,
        status: stored(&status)?,
        makers: makers.into_iter().map(UserId::from_uuid).collect(),
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        updated_by: UserId::from_uuid(row.try_get("updated_by").map_err(db)?),
        updated_at: row.try_get("updated_at").map_err(db)?,
        confirmed_by: user("confirmed_by")?,
        confirmed_at: row.try_get("confirmed_at").map_err(db)?,
        customer_code: row.try_get("customer_code").map_err(db)?,
        customer_name: row.try_get("customer_name").map_err(db)?,
        price_level: level.as_deref().map(stored).transpose()?,
        hold_expires_at: row.try_get("hold_expires_at").map_err(db)?,
        approved_at: row.try_get("approved_at").map_err(db)?,
        cancelled_by: user("cancelled_by")?,
        cancelled_at: row.try_get("cancelled_at").map_err(db)?,
        cancel_reason: row.try_get("cancel_reason").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
        lines: Vec::new(),
        exceptions: Vec::new(),
    })
}

fn line_row(row: &PgRow) -> AppResult<OrderLine> {
    let if_short: String = row.try_get("if_short").map_err(db)?;
    Ok(OrderLine {
        line_no: row.try_get("line_no").map_err(db)?,
        sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
        unit_code: row.try_get("unit_code").map_err(db)?,
        per_unit: row.try_get("per_unit").map_err(db)?,
        quantity: row.try_get("quantity").map_err(db)?,
        if_short: stored(&if_short)?,
        override_price: opt_decimal(row, "override_price")?,
        override_reason: row.try_get("override_reason").map_err(db)?,
        unit_price: opt_decimal(row, "unit_price")?,
        price_source: row.try_get("price_source").map_err(db)?,
        list_price: opt_decimal(row, "list_price")?,
        below_minimum: row.try_get("below_minimum").map_err(db)?,
        reserved_quantity: row.try_get("reserved_quantity").map_err(db)?,
        picked_quantity: row.try_get("picked_quantity").map_err(db)?,
        staged_quantity: row.try_get("staged_quantity").map_err(db)?,
        packed_quantity: row.try_get("packed_quantity").map_err(db)?,
        in_transit_quantity: row.try_get("in_transit_quantity").map_err(db)?,
        delivered_quantity: row.try_get("delivered_quantity").map_err(db)?,
        backordered_quantity: row.try_get("backordered_quantity").map_err(db)?,
        cancelled_quantity: row.try_get("cancelled_quantity").map_err(db)?,
        cancel_reason: row.try_get("cancel_reason").map_err(db)?,
        backordered_at: row.try_get("backordered_at").map_err(db)?,
        batches: Vec::new(),
    })
}

fn exception_row(row: &PgRow) -> AppResult<OrderException> {
    let kind: String = row.try_get("kind").map_err(db)?;
    let status: String = row.try_get("status").map_err(db)?;
    Ok(OrderException {
        id: OrderExceptionId::from_uuid(row.try_get("id").map_err(db)?),
        number: row.try_get("number").map_err(db)?,
        kind: stored(&kind)?,
        line_no: row.try_get("line_no").map_err(db)?,
        reason: row.try_get("reason").map_err(db)?,
        detail: row.try_get("detail").map_err(db)?,
        status: stored(&status)?,
        requested_by: UserId::from_uuid(row.try_get("requested_by").map_err(db)?),
        requested_at: row.try_get("requested_at").map_err(db)?,
        decided_by: row
            .try_get::<Option<Uuid>, _>("decided_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        decided_at: row.try_get("decided_at").map_err(db)?,
        comment: row.try_get("comment").map_err(db)?,
    })
}

/// The order with its lines and exceptions, and whether its hold has run out (database clock
/// at the moment of reading, not the transaction's start).
async fn load_order(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesOrderId,
    lock: bool,
) -> AppResult<Option<(SalesOrder, bool)>> {
    let row = sqlx::query(AssertSqlSafe(format!(
        "SELECT {ORDER_COLUMNS} FROM sales_orders WHERE organization_id = $1 AND id = $2{}",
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
    let hold_over: bool = row.try_get("hold_over").map_err(db)?;
    let mut order = order_row(&row)?;
    order.lines = sqlx::query(AssertSqlSafe(format!(
        "SELECT {LINE_COLUMNS} FROM sales_order_lines WHERE order_id = $1 ORDER BY line_no"
    )))
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(line_row)
    .collect::<AppResult<_>>()?;
    let held = sqlx::query(
        "SELECT r.source_line, b.lot_number, b.expires_on,
                sum(r.base_quantity - r.consumed_quantity)::bigint AS base_quantity
         FROM stock_reservations r
         JOIN batches b ON b.id = r.batch_id
         WHERE r.organization_id = $1 AND r.source_kind = $2 AND r.source_id = $3
           AND r.status = 'active'
         GROUP BY r.source_line, b.id, b.lot_number, b.expires_on
         HAVING sum(r.base_quantity - r.consumed_quantity) > 0
         ORDER BY r.source_line, b.expires_on, b.lot_number",
    )
    .bind(org.as_uuid())
    .bind(SALES_ORDER_SOURCE)
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for row in &held {
        let line_no: i32 = row.try_get("source_line").map_err(db)?;
        if let Some(line) = order.lines.iter_mut().find(|l| l.line_no == line_no) {
            line.batches.push(ReservedBatch {
                lot_number: row.try_get("lot_number").map_err(db)?,
                expires_on: row.try_get("expires_on").map_err(db)?,
                base_quantity: row.try_get("base_quantity").map_err(db)?,
            });
        }
    }
    order.exceptions = sqlx::query(AssertSqlSafe(format!(
        "SELECT {EXCEPTION_COLUMNS} FROM sales_order_exceptions WHERE order_id = $1 ORDER BY number"
    )))
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(exception_row)
    .collect::<AppResult<_>>()?;
    Ok(Some((order, hold_over)))
}

async fn locked(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesOrderId,
    expected_version: i32,
) -> AppResult<(SalesOrder, bool)> {
    let found = load_order(conn, org, id, true)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    check_version(found.0.version, expected_version)?;
    Ok(found)
}

async fn reload(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesOrderId,
) -> AppResult<SalesOrder> {
    load_order(conn, org, id, false)
        .await?
        .map(|(o, _)| o)
        .ok_or_else(|| AppError::internal("order vanished"))
}

fn audit_view(o: &SalesOrder) -> serde_json::Value {
    json!({
        "number": order_code(o.number),
        "status": o.status.as_str(),
        "customer_id": o.customer_id,
        "site_id": o.site_id,
        "channel": o.channel.as_str(),
        "salesperson_id": o.salesperson(),
        "received_by": o.received_by,
        "customer_po": o.customer_po,
        "fulfilment": o.fulfilment.as_str(),
        "version": o.version,
        "total": o.total().to_string(),
        "lines": o.lines.iter().map(|l| json!({
            "line_no": l.line_no, "sku_id": l.sku_id, "unit_code": l.unit_code,
            "quantity": l.quantity, "if_short": l.if_short.as_str(),
            "override_price": l.override_price.map(|p| p.to_string()),
            "unit_price": l.unit_price.map(|p| p.to_string()),
            "reserved": l.reserved_quantity, "backordered": l.backordered_quantity,
            "cancelled": l.cancelled_quantity,
        })).collect::<Vec<_>>(),
    })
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

fn source(id: SalesOrderId) -> ReservationSource {
    ReservationSource {
        kind: SALES_ORDER_SOURCE.into(),
        id: id.as_uuid(),
    }
}

const ATTACHMENT_COLUMNS: &str =
    "id, order_id, file_name, content_type, size_bytes, uploaded_by, uploaded_at";

fn attachment_row(row: &PgRow) -> AppResult<OrderAttachment> {
    Ok(OrderAttachment {
        id: SalesOrderAttachmentId::from_uuid(row.try_get("id").map_err(db)?),
        order_id: SalesOrderId::from_uuid(row.try_get("order_id").map_err(db)?),
        file_name: row.try_get("file_name").map_err(db)?,
        content_type: row.try_get("content_type").map_err(db)?,
        size_bytes: row.try_get("size_bytes").map_err(db)?,
        uploaded_by: UserId::from_uuid(row.try_get("uploaded_by").map_err(db)?),
        uploaded_at: row.try_get("uploaded_at").map_err(db)?,
    })
}

fn delivery_json(o: &SalesOrder) -> serde_json::Value {
    json!({
        "fulfilment": o.fulfilment.as_str(),
        "delivery_label": o.delivery.as_ref().map(|d| d.label.clone()),
        "delivery_address": o.delivery.as_ref().map(|d| d.address.clone()),
        "delivery_town": o.delivery.as_ref().and_then(|d| d.town.clone()),
        "requested_delivery_on": o.requested_delivery_on.map(|d| d.to_string()),
    })
}

/// Whether the order waits on a pending stop of a delivery run.
async fn on_run(conn: &mut PgConnection, id: SalesOrderId) -> AppResult<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM delivery_run_stops
                        WHERE order_id = $1 AND status = 'pending')",
    )
    .bind(id.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)
}

/// A run planned at the same moment: the database guard refuses the change.
fn delivery_error(e: sqlx::Error, number: i32) -> AppError {
    let guarded = e
        .as_database_error()
        .is_some_and(|d| d.message().contains("delivery changes only before"));
    if guarded {
        AppError::InvalidState(format!(
            "{} is on a delivery run: its delivery no longer changes",
            order_code(number)
        ))
    } else {
        order_error(e)
    }
}

/// Search text with LIKE's wildcards taken literally.
fn like_text(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn not_status(o: &SalesOrder, doing: &str) -> AppError {
    AppError::InvalidState(format!(
        "{} is {}; it cannot be {doing}",
        order_code(o.number),
        o.status
    ))
}

async fn write_lines(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SalesOrderId,
    lines: &[DraftLine],
) -> AppResult<()> {
    sqlx::query("DELETE FROM sales_order_lines WHERE order_id = $1")
        .bind(id.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(order_error)?;
    for (i, l) in lines.iter().enumerate() {
        sqlx::query(
            "INSERT INTO sales_order_lines (order_id, organization_id, line_no, sku_id, unit_code,
                 sku_uom_id, per_unit, quantity, if_short, override_price, override_reason)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::sales_order_short_action,
                     $10::numeric, $11)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(i32::try_from(i + 1).map_err(AppError::internal)?)
        .bind(l.sku.as_uuid())
        .bind(&l.unit_code)
        .bind(l.sku_uom_id.map(|u| u.as_uuid()))
        .bind(l.per_unit)
        .bind(l.quantity)
        .bind(l.if_short.as_str())
        .bind(l.override_price.map(|p| p.to_string()))
        .bind(l.override_reason.as_deref())
        .execute(&mut *conn)
        .await
        .map_err(order_error)?;
    }
    Ok(())
}

/// Serializes credit decisions for one customer (rule 5).
async fn lock_customer(
    conn: &mut PgConnection,
    org: OrganizationId,
    customer: CustomerId,
) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("customer_credit:{org}:{customer}"))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    Ok(())
}

/// The number of the pick list an order (or one of its lines) is waiting on, if any.
async fn pending_pick(
    conn: &mut PgConnection,
    order: SalesOrderId,
    line: Option<i32>,
) -> AppResult<Option<i32>> {
    sqlx::query_scalar(
        "SELECT p.number FROM pick_list_lines pl JOIN pick_lists p ON p.id = pl.pick_list_id
         WHERE pl.order_id = $1 AND pl.status = 'pending'
           AND ($2::int IS NULL OR pl.order_line_no = $2)
         ORDER BY p.number LIMIT 1",
    )
    .bind(order.as_uuid())
    .bind(line)
    .fetch_optional(conn)
    .await
    .map_err(db)
}

/// VAT percent in force today (Nairobi) on each SKU's product (finance Q3; 0 when no tax or
/// invoicing settings are approved).
async fn vat_rates_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    skus: &[SkuId],
) -> AppResult<std::collections::BTreeMap<SkuId, Decimal>> {
    let ids: Vec<Uuid> = skus.iter().map(|s| s.as_uuid()).collect();
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT s.id, finance_sales_vat_rate($1, s.product_id,
                    (now() AT TIME ZONE 'Africa/Nairobi')::date)::text
         FROM skus s WHERE s.organization_id = $1 AND s.id = ANY($2)",
    )
    .bind(org.as_uuid())
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    rows.into_iter()
        .map(|(id, rate)| {
            Ok((
                SkuId::from_uuid(id),
                Decimal::from_str_exact(&rate).map_err(AppError::internal)?,
            ))
        })
        .collect()
}

async fn open_orders_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    customer: CustomerId,
    except: Option<SalesOrderId>,
) -> AppResult<Decimal> {
    let text: String = sqlx::query_scalar(
        // Open order value plus delivered value not yet in a customer balance (G11).
        "SELECT customer_open_orders_except($1, $2, $3)::numeric(16,2)::text",
    )
    .bind(org.as_uuid())
    .bind(customer.as_uuid())
    .bind(except.map(|e| e.as_uuid()))
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    Decimal::from_str_exact(&text).map_err(AppError::internal)
}

/// Puts every line back to unconfirmed (a rejection) or clears the split before a new
/// confirmation (the hold ran out).
async fn reset_lines(conn: &mut PgConnection, id: SalesOrderId, prices: bool) -> AppResult<()> {
    sqlx::query(
        "UPDATE sales_order_lines
         SET reserved_quantity = 0, backordered_quantity = 0, cancelled_quantity = 0,
             backordered_at = NULL, cancel_reason = NULL,
             unit_price = CASE WHEN $2 THEN NULL ELSE unit_price END,
             price_source = CASE WHEN $2 THEN NULL ELSE price_source END,
             list_price = CASE WHEN $2 THEN NULL ELSE list_price END,
             below_minimum = CASE WHEN $2 THEN NULL ELSE below_minimum END
         WHERE order_id = $1",
    )
    .bind(id.as_uuid())
    .bind(prices)
    .execute(&mut *conn)
    .await
    .map_err(order_error)?;
    Ok(())
}

async fn void_pending(conn: &mut PgConnection, id: SalesOrderId) -> AppResult<()> {
    sqlx::query("UPDATE sales_order_exceptions SET status = 'void' WHERE order_id = $1 AND status = 'pending'")
        .bind(id.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(order_error)?;
    Ok(())
}

/// Moves the hold of an order awaiting approval, and refuses with `HOLD_EXPIRED` unless every
/// unit its lines say is reserved is still held. The expiry job may expire the reservations
/// between this transaction's start and its update (it does not lock the order); the update
/// then waits for it, sees them expired and changes fewer rows, and the whole command rolls
/// back instead of confirming or extending an order that holds nothing.
async fn extend_held(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    order: &SalesOrder,
    hold: ReservationHold,
) -> AppResult<()> {
    let expected: i64 = order
        .lines
        .iter()
        .map(|l| l.reserved_quantity * l.per_unit)
        .sum();
    let held: i64 = extend_in(conn, meta, &source(order.id), hold)
        .await?
        .iter()
        .map(|r| r.base_quantity - r.consumed_quantity)
        .sum();
    if held != expected {
        return Err(hold_expired(order));
    }
    Ok(())
}

fn hold_expired(order: &SalesOrder) -> AppError {
    AppError::Precondition {
        code: "HOLD_EXPIRED",
        message: format!(
            "the 4-hour hold on {}'s stock ran out: the order must be confirmed again",
            order_code(order.number)
        ),
    }
}

impl SalesOrderStore for PgDirectory {
    async fn replayed(
        &self,
        meta: &CommandMeta,
        command: OrderCommand,
    ) -> AppResult<Option<SalesOrder>> {
        let scope = match command {
            OrderCommand::Confirm => "sales.orders.confirm",
            OrderCommand::Decide => "sales.orders.decide",
            OrderCommand::Cancel => "sales.orders.cancel",
            OrderCommand::ExtendHold => "sales.orders.extend_hold",
            OrderCommand::Allocate => "sales.orders.allocate",
            OrderCommand::ChangeDelivery => "sales.orders.change_delivery",
        };
        let mut conn = self.pool.acquire().await.map_err(db)?;
        peek(&mut conn, meta, scope).await
    }

    async fn create_order(&self, meta: &CommandMeta, draft: &DraftOrder) -> AppResult<SalesOrder> {
        const SCOPE: &str = "sales.orders.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(o) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(o);
        }
        let number: i32 = sqlx::query_scalar(
            "INSERT INTO sales_order_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = sales_order_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = SalesOrderId::new();
        let d = draft.delivery.as_ref();
        sqlx::query(
            "INSERT INTO sales_orders (id, organization_id, number, customer_id, site_id, channel,
                 source_reference, fulfilment, delivery_label, delivery_address, delivery_town,
                 delivery_route_id, requested_delivery_on, note, makers, created_by, updated_by,
                 received_by, salesperson_id, customer_po, source_subject)
             VALUES ($1, $2, $3, $4, $5, $6::sales_order_channel, $7,
                     $8::sales_order_fulfilment, $9, $10, $11, $12, $13, $14, ARRAY[$15::uuid],
                     $15, $15, $16, $17, $18, $19)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(number)
        .bind(draft.customer.as_uuid())
        .bind(draft.site.as_uuid())
        .bind(draft.channel.as_str())
        .bind(draft.source_reference.as_deref())
        .bind(draft.fulfilment.as_str())
        .bind(d.map(|d| d.label.clone()))
        .bind(d.map(|d| d.address.clone()))
        .bind(d.and_then(|d| d.town.clone()))
        .bind(d.and_then(|d| d.route_id).map(|r| r.as_uuid()))
        .bind(draft.requested_delivery_on)
        .bind(draft.note.as_deref())
        .bind(user.as_uuid())
        .bind(draft.received_by.map(|u| u.as_uuid()))
        .bind(draft.salesperson.as_uuid())
        .bind(draft.customer_po.as_deref())
        .bind(draft.source_subject.as_deref())
        .execute(&mut *tx)
        .await
        .map_err(order_error)?;
        write_lines(&mut tx, org, id, &draft.lines).await?;
        let o = reload(&mut tx, org, id).await?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.created",
            id,
            None,
            json!({"after": audit_view(&o)}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &o).await?;
        tx.commit().await.map_err(db)?;
        Ok(o)
    }

    async fn replace_draft(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
        draft: &DraftOrder,
    ) -> AppResult<SalesOrder> {
        const SCOPE: &str = "sales.orders.update";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(o) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(o);
        }
        let (before, _) = locked(&mut tx, org, id, expected_version).await?;
        if before.status != OrderStatus::Draft {
            return Err(not_status(
                &before,
                "edited (rule 8: cancel what is left and start a new order)",
            ));
        }
        let d = draft.delivery.as_ref();
        sqlx::query(
            "UPDATE sales_orders SET site_id = $3, channel = $4::sales_order_channel,
                 source_reference = $5, fulfilment = $6::sales_order_fulfilment,
                 delivery_label = $7, delivery_address = $8, delivery_town = $9,
                 delivery_route_id = $10, requested_delivery_on = $11, note = $12,
                 makers = CASE WHEN $13 = ANY(makers) THEN makers ELSE array_append(makers, $13) END,
                 received_by = $14, salesperson_id = $15, customer_po = $16, source_subject = $17,
                 updated_by = $13, updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(draft.site.as_uuid())
        .bind(draft.channel.as_str())
        .bind(draft.source_reference.as_deref())
        .bind(draft.fulfilment.as_str())
        .bind(d.map(|d| d.label.clone()))
        .bind(d.map(|d| d.address.clone()))
        .bind(d.and_then(|d| d.town.clone()))
        .bind(d.and_then(|d| d.route_id).map(|r| r.as_uuid()))
        .bind(draft.requested_delivery_on)
        .bind(draft.note.as_deref())
        .bind(user.as_uuid())
        .bind(draft.received_by.map(|u| u.as_uuid()))
        .bind(draft.salesperson.as_uuid())
        .bind(draft.customer_po.as_deref())
        .bind(draft.source_subject.as_deref())
        .execute(&mut *tx)
        .await
        .map_err(order_error)?;
        write_lines(&mut tx, org, id, &draft.lines).await?;
        let after = reload(&mut tx, org, id).await?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.updated",
            id,
            None,
            json!({"before": audit_view(&before), "after": audit_view(&after)}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn confirm_order(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        plan: &ConfirmPlan,
    ) -> AppResult<SalesOrder> {
        const SCOPE: &str = "sales.orders.confirm";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(o) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(o);
        }
        let (before, hold_over) = locked(&mut tx, org, id, plan.expected_version).await?;
        let again = before.status == OrderStatus::AwaitingApproval && hold_over;
        if before.status != OrderStatus::Draft && !again {
            return Err(not_status(&before, "confirmed"));
        }
        let planned: BTreeSet<i32> = plan.lines.iter().map(|l| l.line_no).collect();
        let lines: BTreeSet<i32> = before.lines.iter().map(|l| l.line_no).collect();
        if planned != lines || before.lines.is_empty() {
            return Err(AppError::VersionConflict);
        }
        if again {
            // The hold ran out (BD-08): set the old approvals aside and start again.
            void_pending(&mut tx, id).await?;
            release_in(
                &mut tx,
                meta,
                user,
                &source(id),
                None,
                "confirmed again after the hold ran out",
            )
            .await?;
            reset_lines(&mut tx, id, true).await?;
        }
        lock_customer(&mut tx, org, before.customer_id).await?;
        // With VAT classes required, nothing unclassified is sold (plan `finance-revision` 10B).
        let products: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT s.product_id FROM skus s
             WHERE s.organization_id = $1 AND s.id = ANY($2)",
        )
        .bind(org.as_uuid())
        .bind(
            before
                .lines
                .iter()
                .map(|l| l.sku_id.as_uuid())
                .collect::<Vec<_>>(),
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        let today: time::Date =
            sqlx::query_scalar("SELECT (now() AT TIME ZONE 'Africa/Nairobi')::date")
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
        super::vat_classes::require_classified(&mut tx, org, &products, today).await?;

        // What each line can reserve now: whole units, lines of one SKU in line order.
        let skus: BTreeSet<SkuId> = before.lines.iter().map(|l| l.sku_id).collect();
        let mut free = lock_and_free(&mut tx, org, before.site_id, &skus).await?;
        let mut splits = Vec::with_capacity(before.lines.len());
        let mut requests = Vec::new();
        let mut total = Decimal::ZERO;
        // What the order adds to credit used: with VAT (finance Q3).
        let rates = vat_rates_in(&mut tx, org, &skus.iter().copied().collect::<Vec<_>>()).await?;
        let mut with_vat = Decimal::ZERO;
        for l in &before.lines {
            let price = plan
                .lines
                .iter()
                .find(|p| p.line_no == l.line_no)
                .ok_or(AppError::VersionConflict)?;
            let pool = free.entry(l.sku_id).or_default();
            let units = rules::reservable_units(*pool, l.per_unit, l.quantity);
            *pool -= units * l.per_unit;
            let split = rules::split(l.quantity, units, l.if_short);
            if split.reserved > 0 {
                requests.push(ReserveLine {
                    line: l.line_no,
                    sku: l.sku_id,
                    base_quantity: split.reserved * l.per_unit,
                });
            }
            let line_total = rules::line_total(price.unit_price, l.quantity - split.cancelled);
            total += line_total;
            with_vat += line_total
                + cents(
                    line_total * rates.get(&l.sku_id).copied().unwrap_or_default()
                        / Decimal::ONE_HUNDRED,
                );
            splits.push((l, price, split));
        }
        total.rescale(2);

        // Rule 5: the credit test, under the customer lock, on what will be supplied.
        let mut exceptions = plan.exceptions.clone();
        if let Some(check) = &plan.credit {
            let open = open_orders_in(&mut tx, org, before.customer_id, Some(id)).await?;
            with_vat.rescale(2);
            let position = credit::position(Some(check.limit), check.balance, open + with_vat);
            if position.over_limit {
                let detail = json!({
                    "limit": check.limit.to_string(),
                    "balance": check.balance.map(|b| b.to_string()),
                    "open_orders": open.to_string(),
                    "this_order": with_vat.to_string(),
                    "used_after": position.used.to_string(),
                    "over_by": (position.used - check.limit).to_string(),
                });
                match &check.reason {
                    Some(reason) => {
                        exceptions.push(medina_application::ports::sales_orders::NewException {
                            kind: ExceptionKind::Credit,
                            line_no: None,
                            reason: reason.clone(),
                            detail,
                        })
                    }
                    None => {
                        return Err(AppError::Validation(vec![FieldError {
                            field: "credit_reason".into(),
                            message: format!(
                                "this order takes the customer to {} against a limit of {} (over by {}): give a reason to ask the head of branch or the director",
                                position.used,
                                check.limit,
                                position.used - check.limit
                            ),
                        }]));
                    }
                }
            }
        }
        // Exceptions on lines that end up cancelled whole are dropped.
        exceptions.retain(|e| match e.line_no {
            Some(n) => splits
                .iter()
                .any(|(l, _, s)| l.line_no == n && s.reserved + s.backordered > 0),
            None => true,
        });

        let open_units: i64 = splits
            .iter()
            .map(|(_, _, s)| s.reserved + s.backordered)
            .sum();
        let status = rules::status_after_confirm(open_units, exceptions.len());
        let hold = if status == OrderStatus::AwaitingApproval {
            ReservationHold::Until(plan.hold_until)
        } else {
            ReservationHold::UntilReleased
        };
        if !requests.is_empty() && status != OrderStatus::Cancelled {
            let reserved = reserve_in(
                &mut tx,
                meta,
                user,
                &ReserveRequest {
                    site: before.site_id,
                    source: source(id),
                    lines: requests,
                    hold,
                },
            )
            .await?;
            if reserved.iter().any(|r| r.short > 0) {
                return Err(AppError::internal(
                    "stock read under the lock could not be reserved",
                ));
            }
        }
        for (l, price, split) in &splits {
            sqlx::query(
                "UPDATE sales_order_lines
                 SET unit_price = $3::numeric, price_source = $4, list_price = $5::numeric,
                     below_minimum = $6, reserved_quantity = $7, backordered_quantity = $8,
                     cancelled_quantity = $9,
                     cancel_reason = CASE WHEN $9 > 0 THEN 'not enough stock at confirmation' END,
                     backordered_at = CASE WHEN $8 > 0 THEN now() END
                 WHERE order_id = $1 AND line_no = $2",
            )
            .bind(id.as_uuid())
            .bind(l.line_no)
            .bind(price.unit_price.to_string())
            .bind(&price.source)
            .bind(price.list_price.map(|p| p.to_string()))
            .bind(price.below_minimum)
            .bind(split.reserved)
            .bind(split.backordered)
            .bind(split.cancelled)
            .execute(&mut *tx)
            .await
            .map_err(order_error)?;
        }
        let next: i32 = sqlx::query_scalar(
            "SELECT COALESCE(max(number), 0) FROM sales_order_exceptions WHERE order_id = $1",
        )
        .bind(id.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if status == OrderStatus::AwaitingApproval {
            for (i, e) in exceptions.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO sales_order_exceptions (id, organization_id, order_id, number, kind,
                         line_no, reason, detail, requested_by)
                     VALUES ($1, $2, $3, $4, $5::sales_order_exception_kind, $6, $7, $8, $9)",
                )
                .bind(OrderExceptionId::new().as_uuid())
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(next + i32::try_from(i + 1).map_err(AppError::internal)?)
                .bind(e.kind.as_str())
                .bind(e.line_no)
                .bind(&e.reason)
                .bind(&e.detail)
                .bind(user.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(order_error)?;
            }
        }
        sqlx::query(
            "UPDATE sales_orders
             SET status = $3::sales_order_status, confirmed_by = $4, confirmed_at = now(),
                 customer_code = $5, customer_name = $6, price_level = $7::price_level,
                 hold_expires_at = CASE WHEN $3 = 'awaiting_approval' THEN $8 END,
                 approved_at = CASE WHEN $3 = 'confirmed' THEN now() END,
                 cancelled_by = CASE WHEN $3 = 'cancelled' THEN $4 END,
                 cancelled_at = CASE WHEN $3 = 'cancelled' THEN now() END,
                 cancel_reason = CASE WHEN $3 = 'cancelled'
                                      THEN 'no stock for any line, and short lines cancel' END,
                 makers = CASE WHEN $4 = ANY(makers) THEN makers ELSE array_append(makers, $4) END,
                 updated_by = $4, updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(status.as_str())
        .bind(user.as_uuid())
        .bind(&plan.customer_code)
        .bind(&plan.customer_name)
        .bind(plan.price_level.as_str())
        .bind(plan.hold_until)
        .execute(&mut *tx)
        .await
        .map_err(order_error)?;
        let after = reload(&mut tx, org, id).await?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.confirmed",
            id,
            None,
            json!({
                "again": again,
                "exceptions": exceptions.iter().map(|e| json!({
                    "kind": e.kind.as_str(), "line_no": e.line_no, "reason": e.reason,
                    "detail": e.detail,
                })).collect::<Vec<_>>(),
                "after": audit_view(&after),
            }),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn decide_exception(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        input: &ExceptionDecisionInput,
    ) -> AppResult<SalesOrder> {
        const SCOPE: &str = "sales.orders.decide";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(o) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(o);
        }
        let (before, hold_over) = locked(&mut tx, org, id, input.expected_version).await?;
        if before.status != OrderStatus::AwaitingApproval {
            return Err(not_status(&before, "approved or rejected"));
        }
        if before.is_maker(user) {
            return Err(AppError::SelfApproval);
        }
        let exception = before
            .exceptions
            .iter()
            .find(|e| e.id == input.exception)
            .ok_or(AppError::NotFound("order exception"))?;
        if exception.status != ExceptionStatus::Pending {
            return Err(AppError::InvalidState(format!(
                "exception {} of {} is already {}",
                exception.number,
                order_code(before.number),
                exception.status
            )));
        }
        if hold_over && input.decision == ExceptionDecision::Approve {
            return Err(hold_expired(&before));
        }
        let status = match input.decision {
            ExceptionDecision::Approve => "approved",
            ExceptionDecision::Reject => "rejected",
        };
        sqlx::query(
            "UPDATE sales_order_exceptions
             SET status = $2::sales_order_exception_status, decided_by = $3, decided_at = now(),
                 comment = $4
             WHERE id = $1",
        )
        .bind(exception.id.as_uuid())
        .bind(status)
        .bind(user.as_uuid())
        .bind(input.comment.as_deref())
        .execute(&mut *tx)
        .await
        .map_err(order_error)?;
        let pending_left = before
            .exceptions
            .iter()
            .filter(|e| e.status == ExceptionStatus::Pending && e.id != exception.id)
            .count();
        let action = match input.decision {
            ExceptionDecision::Reject => {
                void_pending(&mut tx, id).await?;
                let reason = format!(
                    "the {} exception was rejected: {}",
                    exception.kind,
                    input.comment.as_deref().unwrap_or("")
                );
                let reason: String = reason.chars().take(500).collect();
                release_in(&mut tx, meta, user, &source(id), None, &reason).await?;
                sqlx::query(
                    "UPDATE sales_orders SET status = 'draft', hold_expires_at = NULL,
                         updated_by = $3, updated_at = now(), version = version + 1
                     WHERE organization_id = $1 AND id = $2",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(user.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(order_error)?;
                reset_lines(&mut tx, id, true).await?;
                "sales.order.exception_rejected"
            }
            ExceptionDecision::Approve if pending_left == 0 => {
                extend_held(&mut tx, meta, &before, ReservationHold::UntilReleased).await?;
                sqlx::query(
                    "UPDATE sales_orders SET status = 'confirmed', hold_expires_at = NULL,
                         approved_at = now(), updated_by = $3, updated_at = now(),
                         version = version + 1
                     WHERE organization_id = $1 AND id = $2",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(user.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(order_error)?;
                "sales.order.approved"
            }
            ExceptionDecision::Approve => {
                sqlx::query(
                    "UPDATE sales_orders SET updated_by = $3, updated_at = now(),
                         version = version + 1
                     WHERE organization_id = $1 AND id = $2",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(user.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(order_error)?;
                "sales.order.exception_approved"
            }
        };
        let after = reload(&mut tx, org, id).await?;
        audit_order(
            &mut tx,
            meta,
            action,
            id,
            input.comment.as_deref(),
            json!({
                "exception": {"number": exception.number, "kind": exception.kind.as_str(),
                              "line_no": exception.line_no, "decision": status},
                "status": after.status.as_str(),
            }),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn cancel_order(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        input: &CancelInput,
    ) -> AppResult<SalesOrder> {
        const SCOPE: &str = "sales.orders.cancel";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(o) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(o);
        }
        let (before, hold_over) = locked(&mut tx, org, id, input.expected_version).await?;
        if before.status == OrderStatus::Cancelled {
            return Err(not_status(&before, "cancelled"));
        }
        if !matches!(
            before.status,
            OrderStatus::Draft | OrderStatus::AwaitingApproval
        ) {
            // What is on a pick list is cancelled once the pick is recorded; what was picked
            // into staging or packed goes back to the shelf it came from (`pick_return`,
            // ADR 0016); what is on the road or delivered is not cancelled.
            if let Some(list) = pending_pick(&mut tx, id, input.line_no).await? {
                return Err(AppError::InvalidState(format!(
                    "{} is on pick list {} and being picked; cancel it once the pick is recorded",
                    input
                        .line_no
                        .map_or_else(|| order_code(before.number), |n| format!("line {n}")),
                    super::fulfilment::pick_list_code(list)
                )));
            }
            if input.line_no.is_none() && before.lines.iter().any(|l| l.in_transit_quantity > 0) {
                return Err(AppError::InvalidState(format!(
                    "{} is on the road; record the delivery outcome first",
                    order_code(before.number)
                )));
            }
        }
        let whole = match input.line_no {
            None => true,
            Some(n) => {
                if before.status == OrderStatus::Draft {
                    return Err(AppError::field(
                        "line_no",
                        "edit the draft to remove a line",
                    ));
                }
                let line = before
                    .lines
                    .iter()
                    .find(|l| l.line_no == n)
                    .ok_or_else(|| AppError::field("line_no", "is not a line of this order"))?;
                if line.cancellable() == 0 {
                    return Err(AppError::InvalidState(format!(
                        "line {n} of {} has nothing left to cancel",
                        order_code(before.number)
                    )));
                }
                release_in(&mut tx, meta, user, &source(id), Some(n), &input.reason).await?;
                let returned = super::delivery::return_picked(
                    &mut tx,
                    meta,
                    user,
                    before.site_id,
                    id,
                    Some(n),
                    &input.reason,
                )
                .await?;
                sqlx::query(
                    "UPDATE sales_order_lines
                     SET cancelled_quantity = cancelled_quantity + reserved_quantity
                                              + backordered_quantity + $4,
                         reserved_quantity = 0, backordered_quantity = 0, cancel_reason = $3
                     WHERE order_id = $1 AND line_no = $2",
                )
                .bind(id.as_uuid())
                .bind(n)
                .bind(&input.reason)
                .bind(returned.get(&n).copied().unwrap_or(0))
                .execute(&mut *tx)
                .await
                .map_err(order_error)?;
                // The last open line cancelled cancels the order, unless some of it is on the
                // road or delivered (then its progress decides).
                before
                    .lines
                    .iter()
                    .all(|l| l.line_no == n || l.cancellable() == 0)
                    && before
                        .lines
                        .iter()
                        .all(|l| l.in_transit_quantity + l.delivered_quantity == 0)
            }
        };
        // A cancelled line's own exceptions (a price) go with it. If that leaves an order
        // awaiting approval with nothing to decide, it is confirmed as confirmation would have
        // done, its stock then held until picked or cancelled; after the hold ran out it stays
        // waiting and is confirmed again (BD-08).
        let mut confirms = false;
        if let (false, Some(n)) = (whole, input.line_no) {
            sqlx::query(
                "UPDATE sales_order_exceptions SET status = 'void'
                 WHERE order_id = $1 AND line_no = $2 AND status = 'pending'",
            )
            .bind(id.as_uuid())
            .bind(n)
            .execute(&mut *tx)
            .await
            .map_err(order_error)?;
            let pending_left = before
                .exceptions
                .iter()
                .filter(|e| e.status == ExceptionStatus::Pending && e.line_no != Some(n))
                .count();
            if before.status == OrderStatus::AwaitingApproval && pending_left == 0 && !hold_over {
                let mut rest = before.clone();
                rest.lines.retain(|l| l.line_no != n);
                extend_held(&mut tx, meta, &rest, ReservationHold::UntilReleased).await?;
                confirms = true;
            }
        }
        if whole && before.status != OrderStatus::Draft {
            release_in(&mut tx, meta, user, &source(id), None, &input.reason).await?;
            let returned = super::delivery::return_picked(
                &mut tx,
                meta,
                user,
                before.site_id,
                id,
                None,
                &input.reason,
            )
            .await?;
            for (line_no, units) in &returned {
                sqlx::query(
                    "UPDATE sales_order_lines SET cancelled_quantity = cancelled_quantity + $3
                         WHERE order_id = $1 AND line_no = $2",
                )
                .bind(id.as_uuid())
                .bind(line_no)
                .bind(units)
                .execute(&mut *tx)
                .await
                .map_err(order_error)?;
            }
            sqlx::query(
                    "UPDATE sales_order_lines
                     SET cancelled_quantity = cancelled_quantity + reserved_quantity + backordered_quantity,
                         reserved_quantity = 0, backordered_quantity = 0,
                         cancel_reason = CASE WHEN reserved_quantity + backordered_quantity > 0
                                                   OR line_no = ANY($3)
                                              THEN $2 ELSE cancel_reason END
                     WHERE order_id = $1",
                )
                .bind(id.as_uuid())
                .bind(&input.reason)
                .bind(returned.keys().copied().collect::<Vec<i32>>())
                .execute(&mut *tx)
                .await
                .map_err(order_error)?;
            void_pending(&mut tx, id).await?;
        }
        if whole && before.lines.iter().any(|l| l.delivered_quantity > 0) {
            // Part of it was delivered: the rest is cancelled and the order is delivered.
            super::delivery::set_progress(&mut tx, id, user, &input.reason).await?;
        } else if whole {
            sqlx::query(
                "UPDATE sales_orders SET status = 'cancelled', hold_expires_at = NULL,
                     cancelled_by = $3, cancelled_at = now(), cancel_reason = $4,
                     updated_by = $3, updated_at = now(), version = version + 1
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(user.as_uuid())
            .bind(&input.reason)
            .execute(&mut *tx)
            .await
            .map_err(order_error)?;
        } else if before.status != OrderStatus::AwaitingApproval {
            super::delivery::set_progress(&mut tx, id, user, &input.reason).await?;
        } else {
            sqlx::query(
                "UPDATE sales_orders
                 SET status = CASE WHEN $4 THEN 'confirmed'::sales_order_status ELSE status END,
                     hold_expires_at = CASE WHEN $4 THEN NULL ELSE hold_expires_at END,
                     approved_at = CASE WHEN $4 THEN now() ELSE approved_at END,
                     updated_by = $3, updated_at = now(), version = version + 1
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(user.as_uuid())
            .bind(confirms)
            .execute(&mut *tx)
            .await
            .map_err(order_error)?;
        }
        let after = reload(&mut tx, org, id).await?;
        audit_order(
            &mut tx,
            meta,
            if input.line_no.is_some() && !whole {
                "sales.order.line_cancelled"
            } else {
                "sales.order.cancelled"
            },
            id,
            Some(&input.reason),
            json!({"line_no": input.line_no, "before": audit_view(&before), "after": audit_view(&after)}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn extend_hold(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
        until: OffsetDateTime,
    ) -> AppResult<SalesOrder> {
        const SCOPE: &str = "sales.orders.extend_hold";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(o) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(o);
        }
        let (before, hold_over) = locked(&mut tx, org, id, expected_version).await?;
        if before.status != OrderStatus::AwaitingApproval {
            return Err(not_status(&before, "held longer"));
        }
        if hold_over {
            return Err(hold_expired(&before));
        }
        extend_held(&mut tx, meta, &before, ReservationHold::Until(until)).await?;
        sqlx::query(
            "UPDATE sales_orders SET hold_expires_at = $3, updated_by = $4, updated_at = now(),
                 version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(until)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(order_error)?;
        let after = reload(&mut tx, org, id).await?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.hold_extended",
            id,
            None,
            json!({"from": before.hold_expires_at.map(|t| t.unix_timestamp()),
                   "to": until.unix_timestamp()}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn allocate_backorder(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        expected_version: i32,
        line_no: i32,
        quantity: Option<i64>,
    ) -> AppResult<SalesOrder> {
        const SCOPE: &str = "sales.orders.allocate";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(o) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(o);
        }
        let (before, _) = locked(&mut tx, org, id, expected_version).await?;
        if !matches!(
            before.status,
            OrderStatus::Confirmed
                | OrderStatus::Picking
                | OrderStatus::Packed
                | OrderStatus::Dispatched
                | OrderStatus::PartlyDelivered
        ) {
            return Err(not_status(
                &before,
                "allocated (only a confirmed order's backorders are)",
            ));
        }
        let line = before
            .lines
            .iter()
            .find(|l| l.line_no == line_no)
            .ok_or(AppError::NotFound("order line"))?;
        if let Some(list) = pending_pick(&mut tx, id, Some(line_no)).await? {
            return Err(AppError::InvalidState(format!(
                "line {line_no} of {} is being picked on {}; allocate once the pick is recorded",
                order_code(before.number),
                super::fulfilment::pick_list_code(list)
            )));
        }
        if line.backordered_quantity == 0 {
            return Err(AppError::InvalidState(format!(
                "line {line_no} of {} has nothing backordered",
                order_code(before.number)
            )));
        }
        let wanted = quantity.unwrap_or(line.backordered_quantity);
        if wanted > line.backordered_quantity {
            return Err(AppError::field(
                "quantity",
                format!(
                    "at most the {} units backordered",
                    line.backordered_quantity
                ),
            ));
        }
        let free = lock_and_free(&mut tx, org, before.site_id, &BTreeSet::from([line.sku_id]))
            .await?
            .get(&line.sku_id)
            .copied()
            .unwrap_or(0);
        let units = rules::reservable_units(free, line.per_unit, wanted);
        if units == 0 {
            return Err(AppError::Precondition {
                code: "INSUFFICIENT_STOCK",
                message: format!(
                    "no whole {} is free to reserve at the selling site yet",
                    line.unit_code
                ),
            });
        }
        let reserved = reserve_in(
            &mut tx,
            meta,
            user,
            &ReserveRequest {
                site: before.site_id,
                source: source(id),
                lines: vec![ReserveLine {
                    line: line_no,
                    sku: line.sku_id,
                    base_quantity: units * line.per_unit,
                }],
                hold: ReservationHold::UntilReleased,
            },
        )
        .await?;
        if reserved.iter().any(|r| r.short > 0) {
            return Err(AppError::internal(
                "stock read under the lock could not be reserved",
            ));
        }
        sqlx::query(
            "UPDATE sales_order_lines
             SET reserved_quantity = reserved_quantity + $3,
                 backordered_quantity = backordered_quantity - $3
             WHERE order_id = $1 AND line_no = $2",
        )
        .bind(id.as_uuid())
        .bind(line_no)
        .bind(units)
        .execute(&mut *tx)
        .await
        .map_err(order_error)?;
        sqlx::query(
            "UPDATE sales_orders SET updated_by = $3, updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(order_error)?;
        let after = reload(&mut tx, org, id).await?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.backorder_allocated",
            id,
            None,
            json!({"line_no": line_no, "allocated": units, "asked": wanted,
                   "still_backordered": line.backordered_quantity - units}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn get_order(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
    ) -> AppResult<Option<SalesOrder>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        Ok(load_order(&mut conn, organization, id, false)
            .await?
            .map(|(o, _)| o))
    }

    async fn list_orders(
        &self,
        organization: OrganizationId,
        filter: &OrderFilter,
    ) -> AppResult<Vec<SalesOrderSummary>> {
        let visible: Option<Vec<Uuid>> = filter
            .visible
            .as_ref()
            .map(|v| v.iter().map(|b| b.as_uuid()).collect());
        let rows = sqlx::query(
            "SELECT o.id, o.number, o.customer_id, COALESCE(o.customer_code, c.code) AS customer_code,
                    COALESCE(o.customer_name, c.name) AS customer_name, o.site_id,
                    o.channel::text AS channel, o.source_reference, o.status::text AS status,
                    o.customer_po, COALESCE(o.salesperson_id, o.created_by) AS salesperson_id,
                    o.created_by, o.created_at, o.requested_delivery_on, o.hold_expires_at,
                    (SELECT count(*) FROM sales_order_lines l WHERE l.order_id = o.id) AS line_count,
                    (SELECT count(*) FROM sales_order_lines l
                     WHERE l.order_id = o.id AND l.backordered_quantity > 0) AS backordered_lines,
                    (SELECT count(*) FROM sales_order_exceptions e
                     WHERE e.order_id = o.id AND e.status = 'pending') AS pending_exceptions,
                    CASE WHEN o.status = 'draft' THEN NULL ELSE
                        (SELECT COALESCE(sum((l.quantity - l.cancelled_quantity) * l.unit_price), 0)
                         FROM sales_order_lines l WHERE l.order_id = o.id)::numeric(16,2)::text
                    END AS total
             FROM sales_orders o
             JOIN customers c ON c.id = o.customer_id
             WHERE o.organization_id = $1
               AND ($2::sales_order_status IS NULL OR o.status = $2::sales_order_status)
               AND ($3::sales_order_channel IS NULL OR o.channel = $3::sales_order_channel)
               AND ($4::uuid IS NULL OR o.site_id = $4)
               AND ($5::uuid IS NULL OR o.customer_id = $5)
               AND ($6::uuid IS NULL OR o.created_by = $6)
               AND ($7::date IS NULL OR o.created_at >= $7::date::timestamptz)
               AND ($8::date IS NULL OR o.created_at < ($8::date + 1)::timestamptz)
               AND (NOT $9 OR EXISTS (SELECT 1 FROM sales_order_lines l
                                      WHERE l.order_id = o.id AND l.backordered_quantity > 0))
               AND ($10::uuid[] IS NULL OR o.site_id = ANY($10))
               AND ($11::integer IS NULL OR o.number < $11)
               AND ($13::uuid IS NULL OR COALESCE(o.salesperson_id, o.created_by) = $13)
               AND ($14::text IS NULL
                    OR o.number::text = regexp_replace(upper($14), '^SO-0*', '')
                    OR COALESCE(o.customer_code, c.code) ILIKE $14
                    OR COALESCE(o.customer_name, c.name) ILIKE '%' || $14 || '%'
                    OR o.customer_po ILIKE '%' || $14 || '%'
                    OR o.source_reference ILIKE '%' || $14 || '%')
             ORDER BY o.number DESC
             LIMIT $12",
        )
        .bind(organization.as_uuid())
        .bind(filter.status.map(OrderStatus::as_str))
        .bind(filter.channel.map(|c| c.as_str()))
        .bind(filter.site.map(|b| b.as_uuid()))
        .bind(filter.customer.map(|c| c.as_uuid()))
        .bind(filter.created_by.map(|u| u.as_uuid()))
        .bind(filter.from)
        .bind(filter.to)
        .bind(filter.backordered)
        .bind(visible)
        .bind(filter.before)
        .bind(i64::from(filter.limit))
        .bind(filter.salesperson.map(|u| u.as_uuid()))
        .bind(filter.text.as_deref().map(like_text))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let channel: String = r.try_get("channel").map_err(db)?;
                let status: String = r.try_get("status").map_err(db)?;
                Ok(SalesOrderSummary {
                    id: SalesOrderId::from_uuid(r.try_get("id").map_err(db)?),
                    number: r.try_get("number").map_err(db)?,
                    customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
                    customer_code: r.try_get("customer_code").map_err(db)?,
                    customer_name: r.try_get("customer_name").map_err(db)?,
                    site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
                    channel: stored(&channel)?,
                    source_reference: r.try_get("source_reference").map_err(db)?,
                    customer_po: r.try_get("customer_po").map_err(db)?,
                    salesperson_id: UserId::from_uuid(r.try_get("salesperson_id").map_err(db)?),
                    status: stored(&status)?,
                    line_count: r.try_get("line_count").map_err(db)?,
                    total: opt_decimal(r, "total")?,
                    backordered_lines: r.try_get("backordered_lines").map_err(db)?,
                    pending_exceptions: r.try_get("pending_exceptions").map_err(db)?,
                    created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
                    created_at: r.try_get("created_at").map_err(db)?,
                    requested_delivery_on: r.try_get("requested_delivery_on").map_err(db)?,
                    hold_expires_at: r.try_get("hold_expires_at").map_err(db)?,
                })
            })
            .collect()
    }

    async fn list_backorders(
        &self,
        organization: OrganizationId,
        filter: &BackorderFilter,
    ) -> AppResult<Vec<BackorderRow>> {
        let visible: Option<Vec<Uuid>> = filter
            .visible
            .as_ref()
            .map(|v| v.iter().map(|b| b.as_uuid()).collect());
        let rows = sqlx::query(
            "SELECT o.id, o.number, o.version, o.customer_id, o.customer_code, o.customer_name,
                    o.site_id, l.line_no, l.sku_id, l.unit_code, l.per_unit,
                    l.backordered_quantity, l.backordered_at,
                    COALESCE((
                        SELECT sum(GREATEST(s.quantity - balance_reserved(s.organization_id,
                                   s.location_id, s.sku_id, s.batch_id), 0))
                        FROM stock_balances s
                        JOIN locations loc ON loc.id = s.location_id
                        JOIN batches b ON b.id = s.batch_id
                        JOIN branches br ON br.id = s.branch_id
                        WHERE s.organization_id = o.organization_id AND s.branch_id = o.site_id
                          AND s.sku_id = l.sku_id AND s.bucket = 'available' AND s.quantity > 0
                          AND loc.active AND loc.location_type NOT IN ('transit', 'dispatch')
                          AND b.expires_on > (now() AT TIME ZONE br.timezone)::date
                    ), 0)::bigint AS free
             FROM sales_order_lines l
             JOIN sales_orders o ON o.id = l.order_id
             WHERE l.organization_id = $1 AND l.backordered_quantity > 0
               AND o.status IN ('confirmed', 'picking', 'packed', 'dispatched', 'partly_delivered')
               AND ($2::uuid IS NULL OR o.site_id = $2)
               AND ($3::uuid IS NULL OR l.sku_id = $3)
               AND ($4::uuid[] IS NULL OR o.site_id = ANY($4))
             ORDER BY l.backordered_at, o.number, l.line_no
             LIMIT $5",
        )
        .bind(organization.as_uuid())
        .bind(filter.site.map(|b| b.as_uuid()))
        .bind(filter.sku.map(|s| s.as_uuid()))
        .bind(visible)
        .bind(i64::from(filter.limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(BackorderRow {
                    order_id: SalesOrderId::from_uuid(r.try_get("id").map_err(db)?),
                    order_number: r.try_get("number").map_err(db)?,
                    order_version: r.try_get("version").map_err(db)?,
                    customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
                    customer_code: r
                        .try_get::<Option<String>, _>("customer_code")
                        .map_err(db)?
                        .unwrap_or_default(),
                    customer_name: r
                        .try_get::<Option<String>, _>("customer_name")
                        .map_err(db)?
                        .unwrap_or_default(),
                    site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
                    line_no: r.try_get("line_no").map_err(db)?,
                    sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
                    unit_code: r.try_get("unit_code").map_err(db)?,
                    per_unit: r.try_get("per_unit").map_err(db)?,
                    backordered_quantity: r.try_get("backordered_quantity").map_err(db)?,
                    backordered_at: r
                        .try_get::<Option<OffsetDateTime>, _>("backordered_at")
                        .map_err(db)?
                        .unwrap_or(OffsetDateTime::UNIX_EPOCH),
                    available_to_promise: r.try_get("free").map_err(db)?,
                })
            })
            .collect()
    }

    async fn change_delivery(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        change: &DeliveryChange,
    ) -> AppResult<SalesOrder> {
        const SCOPE: &str = "sales.orders.change_delivery";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(o) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(o);
        }
        let (before, _) = locked(&mut tx, org, id, change.expected_version).await?;
        let running = on_run(&mut tx, id).await?;
        if !rules::delivery_changeable(before.status, running) {
            return Err(not_status(
                &before,
                if running {
                    "given another delivery: it is on a delivery run"
                } else {
                    "given another delivery"
                },
            ));
        }
        let d = change.delivery.as_ref();
        sqlx::query(
            "UPDATE sales_orders SET fulfilment = $3::sales_order_fulfilment,
                 delivery_label = $4, delivery_address = $5, delivery_town = $6,
                 delivery_route_id = $7, requested_delivery_on = $8,
                 updated_by = $9, updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(change.fulfilment.as_str())
        .bind(d.map(|d| d.label.clone()))
        .bind(d.map(|d| d.address.clone()))
        .bind(d.and_then(|d| d.town.clone()))
        .bind(d.and_then(|d| d.route_id).map(|r| r.as_uuid()))
        .bind(change.requested_delivery_on)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| delivery_error(e, before.number))?;
        let after = reload(&mut tx, org, id).await?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.delivery_changed",
            id,
            None,
            json!({"before": delivery_json(&before), "after": delivery_json(&after)}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn on_delivery_run(
        &self,
        _organization: OrganizationId,
        id: SalesOrderId,
    ) -> AppResult<bool> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        on_run(&mut conn, id).await
    }

    async fn add_attachment(
        &self,
        meta: &CommandMeta,
        id: SalesOrderId,
        file: &NewAttachment,
    ) -> AppResult<OrderAttachment> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let order = load_order(&mut tx, org, id, true)
            .await?
            .map(|(o, _)| o)
            .ok_or(AppError::NotFound("sales order"))?;
        if order.status == OrderStatus::Cancelled {
            return Err(not_status(&order, "given more files"));
        }
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM sales_order_attachments WHERE order_id = $1")
                .bind(id.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
        if count >= rules::MAX_ATTACHMENTS as i64 {
            return Err(AppError::Precondition {
                code: "ATTACHMENT_LIMIT",
                message: format!(
                    "{} already keeps {} files, the most an order keeps",
                    order_code(order.number),
                    rules::MAX_ATTACHMENTS
                ),
            });
        }
        let attachment = SalesOrderAttachmentId::new();
        let size = i32::try_from(file.content.len())
            .map_err(|_| AppError::field("file", "the file is over 10 MiB"))?;
        let row = sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO sales_order_attachments (id, organization_id, order_id, file_name,
                 content_type, size_bytes, sha256, content, uploaded_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             RETURNING {ATTACHMENT_COLUMNS}"
        )))
        .bind(attachment.as_uuid())
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(&file.file_name)
        .bind(file.content_type)
        .bind(size)
        .bind(&file.sha256)
        .bind(&file.content)
        .bind(user.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((_, name)) if name == "sales_order_attachments_same_file" => {
                AppError::Precondition {
                    code: "DUPLICATE_ATTACHMENT",
                    message: format!("{} already keeps this file", order_code(order.number)),
                }
            }
            _ => db(e),
        })?;
        let a = attachment_row(&row)?;
        audit_order(
            &mut tx,
            meta,
            "sales.order.attachment_added",
            id,
            None,
            json!({"attachment_id": a.id, "file_name": a.file_name,
                   "content_type": a.content_type, "size_bytes": a.size_bytes,
                   "sha256": file.sha256}),
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(a)
    }

    async fn list_attachments(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
    ) -> AppResult<Vec<OrderAttachment>> {
        sqlx::query(AssertSqlSafe(format!(
            "SELECT {ATTACHMENT_COLUMNS} FROM sales_order_attachments
             WHERE organization_id = $1 AND order_id = $2 ORDER BY uploaded_at, id"
        )))
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(attachment_row)
        .collect()
    }

    async fn attachment_content(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
        attachment: SalesOrderAttachmentId,
    ) -> AppResult<Option<(OrderAttachment, Vec<u8>)>> {
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {ATTACHMENT_COLUMNS}, content FROM sales_order_attachments
             WHERE organization_id = $1 AND order_id = $2 AND id = $3"
        )))
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .bind(attachment.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.map(|r| Ok((attachment_row(&r)?, r.try_get("content").map_err(db)?)))
            .transpose()
    }

    async fn order_calls(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
    ) -> AppResult<Vec<OrderCall>> {
        let rows = sqlx::query(
            "SELECT k.id, k.number, k.direction::text AS direction, k.status::text AS status,
                    k.outcome::text AS outcome, k.phone, k.agent_id, k.started_at, k.callback_id,
                    cb.reason AS callback_reason
             FROM sales_calls k
             LEFT JOIN sales_callbacks cb ON cb.id = k.callback_id
             WHERE k.organization_id = $1 AND k.order_id = $2
             ORDER BY k.number",
        )
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let direction: String = r.try_get("direction").map_err(db)?;
                let status: String = r.try_get("status").map_err(db)?;
                let outcome: Option<String> = r.try_get("outcome").map_err(db)?;
                Ok(OrderCall {
                    id: CallId::from_uuid(r.try_get("id").map_err(db)?),
                    number: r.try_get("number").map_err(db)?,
                    direction: stored(&direction)?,
                    status: stored(&status)?,
                    outcome: outcome.as_deref().map(stored).transpose()?,
                    phone: r.try_get("phone").map_err(db)?,
                    agent_id: UserId::from_uuid(r.try_get("agent_id").map_err(db)?),
                    started_at: r.try_get("started_at").map_err(db)?,
                    callback_id: r
                        .try_get::<Option<Uuid>, _>("callback_id")
                        .map_err(db)?
                        .map(CallbackId::from_uuid),
                    callback_reason: r.try_get("callback_reason").map_err(db)?,
                })
            })
            .collect()
    }

    async fn order_events(
        &self,
        organization: OrganizationId,
        id: SalesOrderId,
        limit: u32,
    ) -> AppResult<Vec<OrderEvent>> {
        let rows = sqlx::query(
            "SELECT e.id, e.seq, e.action, e.actor_user_id, e.reason, e.occurred_at,
                    COALESCE(u.display_name, e.actor_label) AS actor_name
             FROM audit_events e
             LEFT JOIN users u ON u.id = e.actor_user_id
             WHERE e.organization_id = $1 AND e.object_type = 'sales_order' AND e.object_id = $2
             ORDER BY e.seq
             LIMIT $3",
        )
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(OrderEvent {
                    id: r.try_get("id").map_err(db)?,
                    seq: r.try_get("seq").map_err(db)?,
                    action: r.try_get("action").map_err(db)?,
                    actor_user_id: r
                        .try_get::<Option<Uuid>, _>("actor_user_id")
                        .map_err(db)?
                        .map(UserId::from_uuid),
                    actor_name: r.try_get("actor_name").map_err(db)?,
                    reason: r.try_get("reason").map_err(db)?,
                    occurred_at: r.try_get("occurred_at").map_err(db)?,
                })
            })
            .collect()
    }

    async fn is_member(&self, organization: OrganizationId, user: UserId) -> AppResult<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM memberships
                            WHERE organization_id = $1 AND user_id = $2 AND status = 'active')",
        )
        .bind(organization.as_uuid())
        .bind(user.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    async fn may_sell_at(
        &self,
        organization: OrganizationId,
        user: UserId,
        site: BranchId,
    ) -> AppResult<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM memberships m
                 JOIN membership_roles r ON r.membership_id = m.id
                 JOIN role_permissions rp ON rp.role_code = r.role_code
                 WHERE m.organization_id = $1 AND m.user_id = $2 AND m.status = 'active'
                   AND rp.permission_code = 'sales.order.create'
                   AND (m.all_branches OR EXISTS (
                        SELECT 1 FROM branch_grants g
                        WHERE g.membership_id = m.id AND g.branch_id = $3)))",
        )
        .bind(organization.as_uuid())
        .bind(user.as_uuid())
        .bind(site.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    async fn general_sale_skus(
        &self,
        organization: OrganizationId,
        skus: &[SkuId],
    ) -> AppResult<std::collections::BTreeSet<SkuId>> {
        let ids: Vec<Uuid> = skus.iter().map(|s| s.as_uuid()).collect();
        let rows: Vec<Uuid> = sqlx::query_scalar(
            "SELECT s.id FROM skus s
             JOIN product_profiles pp
               ON pp.organization_id = s.organization_id AND pp.product_id = s.product_id
             WHERE s.organization_id = $1 AND s.id = ANY($2) AND pp.general_sale",
        )
        .bind(organization.as_uuid())
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        Ok(rows.into_iter().map(SkuId::from_uuid).collect())
    }

    async fn vat_rates(
        &self,
        organization: OrganizationId,
        skus: &[SkuId],
    ) -> AppResult<std::collections::BTreeMap<SkuId, Decimal>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        vat_rates_in(&mut conn, organization, skus).await
    }

    async fn open_orders_value(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        except: Option<SalesOrderId>,
    ) -> AppResult<Decimal> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        open_orders_in(&mut conn, organization, customer, except).await
    }
}
