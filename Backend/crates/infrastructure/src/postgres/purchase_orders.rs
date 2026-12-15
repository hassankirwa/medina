//! Purchase order store (increment 7.2, ADR 0013). Each command is one transaction with its
//! audit event; lifecycle steps lock the order row, as goods receipts will (step 7.3).

use std::collections::BTreeMap;

use medina_application::catalogue::{convert, invalid_uom};
use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::catalogue::ApprovedUnit;
use medina_application::ports::procurement::{
    NewOrderLine, NewPurchaseOrder, OrderChanges, OrderDocumentFacts, OrderFilter, OrderStep,
    PurchaseOrder, PurchaseOrderLine, PurchaseOrderStore,
};
use medina_application::purchase_orders::{decide_step, line_quantity_error};
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::packaging::{DiscreteQuantity, UnitCode, UnitUse};
use medina_domain::procurement::order::{OrderAction, PurchaseOrderStatus};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, OrganizationId, PurchaseOrderId, SkuId, SkuUomId, SupplierId, SupplierItemId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{AuditEntry, Claim, audit_meta, check_version, claim, complete, db};

const ORDER_COLUMNS: &str = "id, number, supplier_id, branch_id, status::text AS status, \
     expected_on, notes, created_by, created_at, updated_by, updated_at, submitted_by, \
     submitted_at, approved_by, approved_at, return_comment, issue_method, issue_reference, \
     issued_by, issued_at, ended_by, ended_at, end_reason, version";
const LINE_COLUMNS: &str = "purchase_order_id, line_no, sku_id, supplier_item_id, sku_uom_id, \
     unit_code, conversion_version, factor_numerator, factor_denominator, quantity, \
     base_quantity, unit_price::text AS unit_price, received_quantity, bonus_quantity";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("purchase orders are kept by signed-in staff".into()))
}

fn user(row: &PgRow, column: &str) -> AppResult<Option<UserId>> {
    let id: Option<Uuid> = row.try_get(column).map_err(db)?;
    Ok(id.map(UserId::from_uuid))
}

fn line_row(row: &PgRow) -> AppResult<PurchaseOrderLine> {
    let price: Option<String> = row.try_get("unit_price").map_err(db)?;
    Ok(PurchaseOrderLine {
        line_no: row.try_get("line_no").map_err(db)?,
        sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
        supplier_item_id: SupplierItemId::from_uuid(row.try_get("supplier_item_id").map_err(db)?),
        sku_uom_id: SkuUomId::from_uuid(row.try_get("sku_uom_id").map_err(db)?),
        unit_code: row.try_get("unit_code").map_err(db)?,
        conversion_version: row.try_get("conversion_version").map_err(db)?,
        numerator: row.try_get("factor_numerator").map_err(db)?,
        denominator: row.try_get("factor_denominator").map_err(db)?,
        quantity: row.try_get("quantity").map_err(db)?,
        base_quantity: row.try_get("base_quantity").map_err(db)?,
        unit_price: price
            .map(|p| Decimal::from_str_exact(&p).map_err(AppError::internal))
            .transpose()?,
        received_quantity: row.try_get("received_quantity").map_err(db)?,
        bonus_quantity: row.try_get("bonus_quantity").map_err(db)?,
    })
}

fn order_row(row: &PgRow, lines: Vec<PurchaseOrderLine>) -> AppResult<PurchaseOrder> {
    let status: String = row.try_get("status").map_err(db)?;
    let method: Option<String> = row.try_get("issue_method").map_err(db)?;
    Ok(PurchaseOrder {
        id: PurchaseOrderId::from_uuid(row.try_get("id").map_err(db)?),
        number: row.try_get("number").map_err(db)?,
        supplier_id: SupplierId::from_uuid(row.try_get("supplier_id").map_err(db)?),
        branch_id: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
        status: status.parse().map_err(AppError::internal)?,
        expected_on: row.try_get("expected_on").map_err(db)?,
        notes: row.try_get("notes").map_err(db)?,
        lines,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        updated_by: UserId::from_uuid(row.try_get("updated_by").map_err(db)?),
        updated_at: row.try_get("updated_at").map_err(db)?,
        submitted_by: user(row, "submitted_by")?,
        submitted_at: row.try_get("submitted_at").map_err(db)?,
        approved_by: user(row, "approved_by")?,
        approved_at: row.try_get("approved_at").map_err(db)?,
        return_comment: row.try_get("return_comment").map_err(db)?,
        issue_method: method
            .map(|m| m.parse().map_err(AppError::internal))
            .transpose()?,
        issue_reference: row.try_get("issue_reference").map_err(db)?,
        issued_by: user(row, "issued_by")?,
        issued_at: row.try_get("issued_at").map_err(db)?,
        ended_by: user(row, "ended_by")?,
        ended_at: row.try_get("ended_at").map_err(db)?,
        end_reason: row.try_get("end_reason").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
    })
}

/// The lines of `orders`, by order, in line order.
async fn load_lines(
    conn: &mut PgConnection,
    orders: &[Uuid],
) -> AppResult<BTreeMap<Uuid, Vec<PurchaseOrderLine>>> {
    let rows = sqlx::query(AssertSqlSafe(format!(
        "SELECT {LINE_COLUMNS} FROM purchase_order_lines
         WHERE purchase_order_id = ANY($1) ORDER BY purchase_order_id, line_no"
    )))
    .bind(orders)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut lines: BTreeMap<Uuid, Vec<PurchaseOrderLine>> = BTreeMap::new();
    for row in &rows {
        let order: Uuid = row.try_get("purchase_order_id").map_err(db)?;
        lines.entry(order).or_default().push(line_row(row)?);
    }
    Ok(lines)
}

pub(super) async fn load_order(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PurchaseOrderId,
    lock: bool,
) -> AppResult<Option<PurchaseOrder>> {
    let lock = if lock { " FOR UPDATE" } else { "" };
    let Some(row) = sqlx::query(AssertSqlSafe(format!(
        "SELECT {ORDER_COLUMNS} FROM purchase_orders
         WHERE organization_id = $1 AND id = $2{lock}"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let mut lines = load_lines(conn, &[id.as_uuid()]).await?;
    order_row(&row, lines.remove(&id.as_uuid()).unwrap_or_default()).map(Some)
}

/// The supplier must take orders. Shared-locked so a block waits for this order to commit.
async fn check_supplier(
    conn: &mut PgConnection,
    org: OrganizationId,
    supplier: SupplierId,
) -> AppResult<()> {
    let row: Option<(String, bool, bool, Option<String>)> = sqlx::query_as(
        "SELECT code, active, blocked, blocked_reason FROM suppliers
         WHERE organization_id = $1 AND id = $2 FOR SHARE",
    )
    .bind(org.as_uuid())
    .bind(supplier.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    match row {
        None => Err(AppError::NotFound("supplier")),
        Some((code, _, true, reason)) => Err(AppError::Precondition {
            code: "SUPPLIER_BLOCKED",
            message: format!("supplier {code} is blocked: {}", reason.unwrap_or_default()),
        }),
        Some((code, false, _, _)) => Err(AppError::Precondition {
            code: "SUPPLIER_INACTIVE",
            message: format!("supplier {code} is inactive"),
        }),
        Some(_) => Ok(()),
    }
}

async fn check_site(conn: &mut PgConnection, org: OrganizationId, site: BranchId) -> AppResult<()> {
    let active: Option<bool> =
        sqlx::query_scalar("SELECT active FROM branches WHERE organization_id = $1 AND id = $2")
            .bind(org.as_uuid())
            .bind(site.as_uuid())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?;
    match active {
        None => Err(AppError::NotFound("branch")),
        Some(false) => Err(AppError::field(
            "branch_id",
            "the receiving site is inactive",
        )),
        Some(true) => Ok(()),
    }
}

/// A line with everything the order snapshots.
struct ResolvedLine {
    sku: SkuId,
    supplier_item: Uuid,
    sku_uom: Uuid,
    unit_code: String,
    conversion_version: i32,
    numerator: u32,
    denominator: u32,
    quantity: u64,
    base_quantity: u64,
    unit_price: Option<Decimal>,
}

/// Each line needs an approved SKU, an approved purchase unit (in its ordering multiple) and
/// an active item of the supplier for that SKU and unit.
async fn resolve_lines(
    conn: &mut PgConnection,
    org: OrganizationId,
    supplier: SupplierId,
    lines: &[NewOrderLine],
) -> AppResult<Vec<ResolvedLine>> {
    let mut out = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let sku: Option<(String, String)> = sqlx::query_as(
            "SELECT status::text, base_unit FROM skus WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(line.sku.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
        let base_unit = match sku {
            None => return Err(AppError::field(format!("lines[{i}].sku_id"), "no such SKU")),
            Some((status, _)) if status != "approved" => {
                return Err(AppError::Precondition {
                    code: "UNVERIFIED_SKU",
                    message: format!("line {i}: only an approved SKU can be ordered"),
                });
            }
            Some((_, base_unit)) => base_unit,
        };
        let unit = line.unit.as_str();
        let Some(uom) = super::catalogue::approved_uom(conn, org, line.sku, unit).await? else {
            return Err(invalid_uom(
                &format!("lines[{i}].unit_code"),
                format!("the SKU has no approved unit `{unit}`"),
            ));
        };
        let quantity = DiscreteQuantity::new("quantity", line.quantity)
            .map_err(|e| line_quantity_error(i, e))?;
        let approved = ApprovedUnit { base_unit, uom };
        let converted = convert(&approved, UnitUse::Purchase, quantity).map_err(|e| match e {
            AppError::InvalidValue {
                code,
                field,
                message,
            } => AppError::InvalidValue {
                code,
                field: format!(
                    "lines[{i}].{}",
                    if field == "unit" { "unit_code" } else { &field }
                ),
                message,
            },
            other => other,
        })?;
        let item: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM supplier_items
             WHERE organization_id = $1 AND supplier_id = $2 AND sku_id = $3
               AND unit_code = $4 AND active",
        )
        .bind(org.as_uuid())
        .bind(supplier.as_uuid())
        .bind(line.sku.as_uuid())
        .bind(unit)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
        let Some(item) = item else {
            return Err(AppError::Precondition {
                code: "NOT_SUPPLIED",
                message: format!(
                    "line {i}: the supplier has no active item for this SKU in `{unit}`; \
                     add it to the supplier first"
                ),
            });
        };
        out.push(ResolvedLine {
            sku: line.sku,
            supplier_item: item,
            sku_uom: approved.uom.id.as_uuid(),
            unit_code: unit.to_owned(),
            conversion_version: converted.conversion_version,
            numerator: converted.numerator,
            denominator: converted.denominator,
            quantity: converted.quantity,
            base_quantity: converted.base_quantity,
            unit_price: line.unit_price,
        });
    }
    Ok(out)
}

fn to_i64(n: u64) -> AppResult<i64> {
    i64::try_from(n).map_err(AppError::internal)
}

async fn write_lines(
    conn: &mut PgConnection,
    org: OrganizationId,
    order: Uuid,
    lines: &[ResolvedLine],
) -> AppResult<()> {
    sqlx::query("DELETE FROM purchase_order_lines WHERE purchase_order_id = $1")
        .bind(order)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    for (i, l) in lines.iter().enumerate() {
        sqlx::query(
            "INSERT INTO purchase_order_lines
                (purchase_order_id, line_no, organization_id, sku_id, supplier_item_id,
                 sku_uom_id, unit_code, conversion_version, factor_numerator,
                 factor_denominator, quantity, base_quantity, unit_price)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13::numeric)",
        )
        .bind(order)
        .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
        .bind(org.as_uuid())
        .bind(l.sku.as_uuid())
        .bind(l.supplier_item)
        .bind(l.sku_uom)
        .bind(&l.unit_code)
        .bind(l.conversion_version)
        .bind(i32::try_from(l.numerator).map_err(AppError::internal)?)
        .bind(i32::try_from(l.denominator).map_err(AppError::internal)?)
        .bind(to_i64(l.quantity)?)
        .bind(to_i64(l.base_quantity)?)
        .bind(l.unit_price.map(|p| p.to_string()))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

/// Everyone who drafted, edited or submitted the order. Audit events are needed because a
/// returned order forgets its submitter and `updated_by` keeps only the last editor.
async fn makers(
    conn: &mut PgConnection,
    org: OrganizationId,
    order: &PurchaseOrder,
) -> AppResult<Vec<UserId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT actor_user_id FROM audit_events
         WHERE organization_id = $1 AND object_type = 'purchase_order' AND object_id = $2
           AND action = ANY($3) AND actor_user_id IS NOT NULL",
    )
    .bind(org.as_uuid())
    .bind(order.id.as_uuid())
    .bind(
        ["created", "updated", "submitted"]
            .map(|s| format!("procurement.purchase_order.{s}"))
            .to_vec(),
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut makers: Vec<UserId> = ids.into_iter().map(UserId::from_uuid).collect();
    makers.push(order.created_by);
    makers.extend(order.submitted_by);
    makers.sort_by_key(|u| u.as_uuid());
    makers.dedup();
    Ok(makers)
}

fn order_audit(o: &PurchaseOrder) -> serde_json::Value {
    json!({
        "number": o.number, "supplier_id": o.supplier_id, "branch_id": o.branch_id,
        "status": o.status, "expected_on": o.expected_on.map(|d| d.to_string()),
        "notes": o.notes, "lines": o.lines, "version": o.version,
    })
}

fn past(action: OrderAction) -> &'static str {
    match action {
        OrderAction::Submit => "submitted",
        OrderAction::Approve => "approved",
        OrderAction::Return => "returned",
        OrderAction::Issue => "issued",
        OrderAction::Cancel => "cancelled",
        OrderAction::Close => "closed",
    }
}

impl PurchaseOrderStore for PgDirectory {
    async fn create_order(
        &self,
        meta: &CommandMeta,
        new: &NewPurchaseOrder,
    ) -> AppResult<PurchaseOrder> {
        const SCOPE: &str = "procurement.purchase_order.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(order) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(order);
        }
        check_supplier(&mut tx, org, new.supplier).await?;
        check_site(&mut tx, org, new.branch).await?;
        let lines = resolve_lines(&mut tx, org, new.supplier, &new.lines).await?;
        let number: i64 = sqlx::query_scalar(
            "INSERT INTO purchase_order_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = purchase_order_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = PurchaseOrderId::new();
        sqlx::query(
            "INSERT INTO purchase_orders (id, organization_id, number, supplier_id, branch_id,
                                          expected_on, notes, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(number)
        .bind(new.supplier.as_uuid())
        .bind(new.branch.as_uuid())
        .bind(new.expected_on)
        .bind(new.notes.as_deref())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        write_lines(&mut tx, org, id.as_uuid(), &lines).await?;
        let order = load_order(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("purchase order vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.purchase_order.created",
                object_type: "purchase_order",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"after": order_audit(&order)}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &order).await?;
        tx.commit().await.map_err(db)?;
        Ok(order)
    }

    async fn update_order(
        &self,
        meta: &CommandMeta,
        id: PurchaseOrderId,
        expected_version: i32,
        changes: &OrderChanges,
    ) -> AppResult<PurchaseOrder> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before = load_order(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("purchase order"))?;
        check_version(before.version, expected_version)?;
        if !before.status.is_draft() {
            return Err(AppError::InvalidState(format!(
                "only a draft purchase order can be edited; this one is {}",
                before.status
            )));
        }
        if let Some(lines) = &changes.lines {
            let lines = resolve_lines(&mut tx, org, before.supplier_id, lines).await?;
            write_lines(&mut tx, org, id.as_uuid(), &lines).await?;
        }
        sqlx::query(
            "UPDATE purchase_orders SET
                expected_on = CASE WHEN $3 THEN $4 ELSE expected_on END,
                notes = CASE WHEN $5 THEN $6 ELSE notes END,
                version = version + 1, updated_by = $7, updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(changes.expected_on.is_some())
        .bind(changes.expected_on.flatten())
        .bind(changes.notes.is_some())
        .bind(changes.notes.clone().flatten())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = load_order(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("purchase order vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.purchase_order.updated",
                object_type: "purchase_order",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"before": order_audit(&before), "after": order_audit(&after)}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn order_step(
        &self,
        meta: &CommandMeta,
        id: PurchaseOrderId,
        step: &OrderStep,
    ) -> AppResult<PurchaseOrder> {
        let scope = format!("procurement.purchase_order.{}", step.action);
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(order) = claim(&mut tx, meta, &scope).await? {
            return Ok(order);
        }
        let before = load_order(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("purchase order"))?;
        let makers = if step.action == OrderAction::Approve {
            makers(&mut tx, org, &before).await?
        } else {
            Vec::new()
        };
        let next = decide_step(&before, &makers, user, step.action)?;
        match step.action {
            OrderAction::Submit => {
                check_supplier(&mut tx, org, before.supplier_id).await?;
                // The catalogue or the supplier may have changed since the lines were written.
                let asked: Vec<NewOrderLine> = before
                    .lines
                    .iter()
                    .map(|l| {
                        Ok(NewOrderLine {
                            sku: l.sku_id,
                            unit: UnitCode::parse("unit_code", &l.unit_code)
                                .map_err(AppError::internal)?,
                            quantity: u64::try_from(l.quantity).map_err(AppError::internal)?,
                            unit_price: l.unit_price,
                        })
                    })
                    .collect::<AppResult<_>>()?;
                let now = resolve_lines(&mut tx, org, before.supplier_id, &asked).await?;
                for (i, (was, is)) in before.lines.iter().zip(&now).enumerate() {
                    if was.sku_uom_id.as_uuid() != is.sku_uom
                        || was.supplier_item_id.as_uuid() != is.supplier_item
                    {
                        return Err(AppError::Precondition {
                            code: "LINE_OUT_OF_DATE",
                            message: format!(
                                "line {i}: the unit or supplier item changed since the line was \
                                 written; save the lines again"
                            ),
                        });
                    }
                }
            }
            OrderAction::Approve | OrderAction::Issue => {
                check_supplier(&mut tx, org, before.supplier_id).await?;
            }
            OrderAction::Return | OrderAction::Cancel | OrderAction::Close => {}
        }
        let issue = step.issue.as_ref();
        let moved = sqlx::query(
            "UPDATE purchase_orders SET
                status = $3::purchase_order_status,
                submitted_by = CASE $4 WHEN 'submit' THEN $5
                                       WHEN 'return' THEN NULL ELSE submitted_by END,
                submitted_at = CASE $4 WHEN 'submit' THEN now()
                                       WHEN 'return' THEN NULL ELSE submitted_at END,
                approved_by = CASE WHEN $4 = 'approve' THEN $5 ELSE approved_by END,
                approved_at = CASE WHEN $4 = 'approve' THEN now() ELSE approved_at END,
                return_comment = CASE WHEN $4 = 'return' THEN $6 ELSE return_comment END,
                issue_method = CASE WHEN $4 = 'issue' THEN $7 ELSE issue_method END,
                issue_reference = CASE WHEN $4 = 'issue' THEN $8 ELSE issue_reference END,
                issued_by = CASE WHEN $4 = 'issue' THEN $5 ELSE issued_by END,
                issued_at = CASE WHEN $4 = 'issue' THEN now() ELSE issued_at END,
                ended_by = CASE WHEN $4 IN ('cancel', 'close') THEN $5 ELSE ended_by END,
                ended_at = CASE WHEN $4 IN ('cancel', 'close') THEN now() ELSE ended_at END,
                end_reason = CASE WHEN $4 IN ('cancel', 'close') THEN $6 ELSE end_reason END,
                version = version + 1, updated_at = now()
             WHERE organization_id = $1 AND id = $2 AND status = $9::purchase_order_status",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(next.as_str())
        .bind(step.action.as_str())
        .bind(user.as_uuid())
        .bind(step.reason.as_deref())
        .bind(issue.map(|i| i.method.as_str()))
        .bind(issue.and_then(|i| i.reference.as_deref()))
        .bind(before.status.as_str())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        // Belt and braces with the row lock: a step applies only to the status it decided on.
        if moved.rows_affected() != 1 {
            return Err(AppError::InvalidState(
                "the purchase order changed meanwhile; read it again".into(),
            ));
        }
        let after = load_order(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("purchase order vanished"))?;
        let action = format!("procurement.purchase_order.{}", past(step.action));
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: &action,
                object_type: "purchase_order",
                object_id: Some(id.as_uuid()),
                reason: step.reason.as_deref(),
                changes: json!({
                    "from": before.status, "to": after.status, "version": after.version,
                    "issue": step.issue,
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, &scope, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn get_order(
        &self,
        organization: OrganizationId,
        id: PurchaseOrderId,
    ) -> AppResult<Option<PurchaseOrder>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_order(&mut conn, organization, id, false).await
    }

    async fn order_document_facts(
        &self,
        organization: OrganizationId,
        id: PurchaseOrderId,
    ) -> AppResult<OrderDocumentFacts> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let organization_name: String =
            sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
                .bind(organization.as_uuid())
                .fetch_one(&mut *conn)
                .await
                .map_err(db)?;
        let rows = sqlx::query(
            "SELECT l.line_no, i.supplier_item_code
             FROM purchase_order_lines l
             JOIN supplier_items i
               ON i.organization_id = l.organization_id AND i.id = l.supplier_item_id
             WHERE l.organization_id = $1 AND l.purchase_order_id = $2
               AND i.supplier_item_code IS NOT NULL",
        )
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut supplier_item_codes = BTreeMap::new();
        for row in rows {
            supplier_item_codes.insert(
                row.try_get::<i16, _>("line_no").map_err(db)?,
                row.try_get::<String, _>("supplier_item_code").map_err(db)?,
            );
        }
        Ok(OrderDocumentFacts {
            organization_name,
            supplier_item_codes,
        })
    }

    async fn list_orders(
        &self,
        organization: OrganizationId,
        filter: &OrderFilter,
        page: Page,
    ) -> AppResult<Paged<PurchaseOrder>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {ORDER_COLUMNS} FROM purchase_orders
             WHERE organization_id = $1
               AND ($2::purchase_order_status IS NULL OR status = $2::purchase_order_status)
               AND ($3::uuid IS NULL OR supplier_id = $3)
               AND ($4::uuid IS NULL OR branch_id = $4)
               AND ($5::uuid IS NULL
                    OR number < (SELECT number FROM purchase_orders
                                 WHERE organization_id = $1 AND id = $5))
               AND ($7::text IS NULL
                    OR number::text = $7
                    OR EXISTS (SELECT 1 FROM suppliers s
                               WHERE s.id = purchase_orders.supplier_id
                                 AND (' ' || catalogue_search_text(s.code || ' ' || s.name))
                                     LIKE '% ' || catalogue_search_text($7) || '%'))
             ORDER BY number DESC LIMIT $6"
        )))
        .bind(organization.as_uuid())
        .bind(filter.status.map(PurchaseOrderStatus::as_str))
        .bind(filter.supplier.map(|s| s.as_uuid()))
        .bind(filter.branch.map(|b| b.as_uuid()))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .bind(filter.text.as_deref())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let shown = &rows[..rows.len().min(page.limit as usize)];
        let ids = shown
            .iter()
            .map(|r| r.try_get("id").map_err(db))
            .collect::<AppResult<Vec<Uuid>>>()?;
        let mut lines = load_lines(&mut conn, &ids).await?;
        let items = shown
            .iter()
            .zip(&ids)
            .map(|(row, id)| order_row(row, lines.remove(id).unwrap_or_default()))
            .collect::<AppResult<Vec<_>>>()?;
        let next_cursor = (rows.len() > page.limit as usize)
            .then(|| items.last().map(|o: &PurchaseOrder| o.id.as_uuid()))
            .flatten();
        Ok(Paged { items, next_cursor })
    }
}
