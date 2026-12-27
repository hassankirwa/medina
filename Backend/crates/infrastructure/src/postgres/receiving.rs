//! Goods receipt store (increment 7.3, ADR 0013). Posting a receipt is one transaction: the
//! purchase order is locked, every line re-checked, one ledger receipt posted into
//! quarantine, the order's quantities and status moved, the receipt marked posted, audited.

use std::collections::BTreeMap;

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::error::FieldError;
use medina_application::inventory::{line_factor, validate};
use medina_application::ports::catalogue::ApprovedUnit;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_application::ports::procurement::PurchaseOrder;
use medina_application::ports::receiving::{
    GoodsReceipt, GoodsReceiptStore, LandedCharge, NewGoodsReceipt, NewQualityDecision,
    NewReceiptLine, QualityDecision, ReceiptChanges, ReceiptFilter, ReceiptLine, ReceiptLineCost,
};
use medina_application::receiving::stored_expiry;
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{LotNumber, PostingKind, StockBucket};
use medina_domain::procurement::quality::{OverDecision, QualityOutcome, decide};
use medina_domain::procurement::receipt::{
    OverReceipt, ReceiptStatus, can_receive, receive, status_after_receipt,
};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BatchId, BranchId, GoodsReceiptId, LocationId, OrganizationId, PostingId, PurchaseOrderId,
    QualityDecisionId, QualityReviewId, SkuId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::costing::{cost_receipt, line_prices};
use super::inventory::{commit_ledger, post_in};
use super::purchase_orders::load_order;
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

/// The ledger source kind of a goods receipt.
pub const RECEIPT_SOURCE: &str = "goods_receipt";

/// The ledger source kind of a quality release or hold (`quality_decisions_guard`).
pub const DECISION_SOURCE: &str = "quality_decision";

pub(crate) const DECISION_COLUMNS: &str = "id, goods_receipt_id, receipt_line_no, branch_id, \
     outcome::text AS outcome, from_bucket::text AS from_bucket, bucket::text AS bucket, \
     quantity, unit_code, base_quantity, reason, posting_id, decided_by, decided_at, review_id";

/// A receipt line's base quantity into quarantine (the entry of the receipt's posting for its
/// batch), and what was released and held since. `r` is the line, `g` its receipt.
pub(crate) const LINE_QUALITY: &str = "\
    COALESCE((SELECT e.quantity FROM inventory_entries e
              WHERE e.posting_id = g.posting_id AND e.batch_id = r.batch_id
                AND e.location_id = g.location_id AND e.bucket = 'quarantine'), 0)
        AS received_base_quantity,
    COALESCE((SELECT sum(d.base_quantity) FROM quality_decisions d
              WHERE d.goods_receipt_id = r.goods_receipt_id AND d.receipt_line_no = r.line_no
                AND d.outcome = 'release'), 0)::bigint AS released_base_quantity,
    COALESCE((SELECT sum(d.base_quantity) FROM quality_decisions d
              WHERE d.goods_receipt_id = r.goods_receipt_id AND d.receipt_line_no = r.line_no
                AND d.outcome = 'hold'), 0)::bigint AS held_base_quantity,
    COALESCE((SELECT sum(d.base_quantity) FROM quality_decisions d
              WHERE d.goods_receipt_id = r.goods_receipt_id AND d.receipt_line_no = r.line_no
                AND d.outcome = 'reject'), 0)::bigint AS rejected_base_quantity,
    COALESCE((SELECT sum(CASE WHEN d.from_bucket = 'on_hold' THEN -d.base_quantity
                              WHEN d.bucket = 'on_hold' THEN d.base_quantity ELSE 0 END)
              FROM quality_decisions d
              WHERE d.goods_receipt_id = r.goods_receipt_id AND d.receipt_line_no = r.line_no),
             0)::bigint AS on_hold_base_quantity,
    (COALESCE((SELECT e.quantity FROM inventory_entries e
               WHERE e.posting_id = g.posting_id AND e.batch_id = r.batch_id
                 AND e.location_id = g.location_id AND e.bucket = 'quarantine'), 0)
     - COALESCE((SELECT sum(d.base_quantity) FROM quality_decisions d
                  WHERE d.goods_receipt_id = r.goods_receipt_id AND d.receipt_line_no = r.line_no
                    AND d.from_bucket = 'quarantine'), 0))::bigint
        AS in_quarantine_base_quantity";

const RECEIPT_COLUMNS: &str = "id, number, purchase_order_id, branch_id, location_id, \
     supplier_document, received_on, notes, status::text AS status, posting_id, posted_by, \
     posted_at, created_by, created_at, updated_by, updated_at, version";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("goods are received by a signed-in person".into()))
}

fn decimal_column(row: &PgRow, column: &str) -> AppResult<Option<Decimal>> {
    let text: Option<String> = row.try_get(column).map_err(db)?;
    text.map(|t| Decimal::from_str_exact(&t).map_err(AppError::internal))
        .transpose()
}

fn line_cost(row: &PgRow) -> AppResult<Option<ReceiptLineCost>> {
    let Some(base_quantity) = row
        .try_get::<Option<i64>, _>("cost_base_quantity")
        .map_err(db)?
    else {
        return Ok(None);
    };
    let required = |column: &str| {
        decimal_column(row, column)?
            .ok_or_else(|| AppError::internal(format!("a line cost lacks {column}")))
    };
    Ok(Some(ReceiptLineCost {
        base_quantity,
        unit_price: decimal_column(row, "cost_unit_price")?,
        price_source: row.try_get("price_source").map_err(db)?,
        goods_value: required("goods_value")?,
        charges: required("charges")?,
        unrecoverable_vat: required("unrecoverable_vat")?,
        landed_value: required("landed_value")?,
        unit_cost: required("unit_cost")?,
    }))
}

fn line_row(row: &PgRow) -> AppResult<ReceiptLine> {
    let precision: String = row.try_get("expiry_precision").map_err(db)?;
    let batch: Option<Uuid> = row.try_get("batch_id").map_err(db)?;
    Ok(ReceiptLine {
        line_no: row.try_get("line_no").map_err(db)?,
        order_line_no: row.try_get("order_line_no").map_err(db)?,
        sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
        unit_code: row.try_get("unit_code").map_err(db)?,
        quantity: row.try_get("quantity").map_err(db)?,
        bonus_quantity: row.try_get("bonus_quantity").map_err(db)?,
        lot_number: row.try_get("lot_number").map_err(db)?,
        expires_on: row.try_get("expires_on").map_err(db)?,
        expiry_precision: precision.parse().map_err(AppError::internal)?,
        manufactured_on: row.try_get("manufactured_on").map_err(db)?,
        unit_price: decimal_column(row, "unit_price")?,
        batch_id: batch.map(BatchId::from_uuid),
        cost: line_cost(row)?,
        received_base_quantity: row.try_get("received_base_quantity").map_err(db)?,
        released_base_quantity: row.try_get("released_base_quantity").map_err(db)?,
        held_base_quantity: row.try_get("held_base_quantity").map_err(db)?,
        rejected_base_quantity: row.try_get("rejected_base_quantity").map_err(db)?,
        on_hold_base_quantity: row.try_get("on_hold_base_quantity").map_err(db)?,
        in_quarantine_base_quantity: row.try_get("in_quarantine_base_quantity").map_err(db)?,
    })
}

pub(crate) fn decision_row(row: &PgRow) -> AppResult<QualityDecision> {
    let outcome: String = row.try_get("outcome").map_err(db)?;
    let bucket: String = row.try_get("bucket").map_err(db)?;
    let from_bucket: String = row.try_get("from_bucket").map_err(db)?;
    let review: Option<Uuid> = row.try_get("review_id").map_err(db)?;
    Ok(QualityDecision {
        id: QualityDecisionId::from_uuid(row.try_get("id").map_err(db)?),
        goods_receipt_id: GoodsReceiptId::from_uuid(row.try_get("goods_receipt_id").map_err(db)?),
        receipt_line_no: row.try_get("receipt_line_no").map_err(db)?,
        branch_id: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
        outcome: outcome.parse().map_err(AppError::internal)?,
        from_bucket: from_bucket.parse().map_err(AppError::internal)?,
        bucket: bucket.parse().map_err(AppError::internal)?,
        quantity: row.try_get("quantity").map_err(db)?,
        unit_code: row.try_get("unit_code").map_err(db)?,
        base_quantity: row.try_get("base_quantity").map_err(db)?,
        reason: row.try_get("reason").map_err(db)?,
        posting_id: PostingId::from_uuid(row.try_get("posting_id").map_err(db)?),
        decided_by: UserId::from_uuid(row.try_get("decided_by").map_err(db)?),
        decided_at: row.try_get("decided_at").map_err(db)?,
        review_id: review.map(QualityReviewId::from_uuid),
    })
}

/// The ledger names a decision's two lines `lines[0]` and `lines[1]`; the client sent one
/// quantity and unit.
fn decision_field(error: AppError) -> AppError {
    let strip = |field: String| match field.split_once("].") {
        Some((head, "unit")) if head.starts_with("lines[") => "unit_code".to_owned(),
        Some((head, rest)) if head.starts_with("lines[") => rest.to_owned(),
        _ if field == "unit" => "unit_code".to_owned(),
        _ => field,
    };
    match error {
        AppError::Validation(fields) => AppError::Validation(
            fields
                .into_iter()
                .map(|f| FieldError {
                    field: strip(f.field),
                    message: f.message,
                })
                .collect(),
        ),
        AppError::InvalidValue {
            code,
            field,
            message,
        } => AppError::InvalidValue {
            code,
            field: strip(field),
            message,
        },
        other => other,
    }
}

fn over_decision(line_no: i16, e: OverDecision) -> AppError {
    AppError::Precondition {
        code: "OVER_RELEASE",
        message: format!(
            "receipt line {line_no} put {} base units into quarantine and {} are already \
             released or held; {} more is too many",
            e.received, e.decided, e.asked
        ),
    }
}

fn receipt_row(
    row: &PgRow,
    lines: Vec<ReceiptLine>,
    landed_costs: Vec<LandedCharge>,
) -> AppResult<GoodsReceipt> {
    let status: String = row.try_get("status").map_err(db)?;
    let posting: Option<Uuid> = row.try_get("posting_id").map_err(db)?;
    let posted_by: Option<Uuid> = row.try_get("posted_by").map_err(db)?;
    Ok(GoodsReceipt {
        id: GoodsReceiptId::from_uuid(row.try_get("id").map_err(db)?),
        number: row.try_get("number").map_err(db)?,
        purchase_order_id: PurchaseOrderId::from_uuid(
            row.try_get("purchase_order_id").map_err(db)?,
        ),
        branch_id: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
        location_id: LocationId::from_uuid(row.try_get("location_id").map_err(db)?),
        supplier_document: row.try_get("supplier_document").map_err(db)?,
        received_on: row.try_get("received_on").map_err(db)?,
        notes: row.try_get("notes").map_err(db)?,
        status: status.parse().map_err(AppError::internal)?,
        lines,
        landed_costs,
        posting_id: posting.map(PostingId::from_uuid),
        posted_by: posted_by.map(UserId::from_uuid),
        posted_at: row.try_get("posted_at").map_err(db)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        updated_by: UserId::from_uuid(row.try_get("updated_by").map_err(db)?),
        updated_at: row.try_get("updated_at").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
    })
}

async fn load_lines(
    conn: &mut PgConnection,
    receipts: &[Uuid],
) -> AppResult<BTreeMap<Uuid, Vec<ReceiptLine>>> {
    let rows = sqlx::query(AssertSqlSafe(format!(
        "SELECT r.goods_receipt_id, r.line_no, r.order_line_no, o.sku_id, o.unit_code,
                r.quantity, r.bonus_quantity, r.lot_number, r.expires_on,
                r.expiry_precision::text AS expiry_precision, r.manufactured_on, r.batch_id,
                r.unit_price::text AS unit_price, c.base_quantity AS cost_base_quantity,
                c.unit_price::text AS cost_unit_price, c.price_source,
                c.goods_value::text AS goods_value, c.charges::text AS charges,
                c.landed_value::text AS landed_value, c.unit_cost::text AS unit_cost,
                c.unrecoverable_vat::text AS unrecoverable_vat,
                {LINE_QUALITY}
         FROM goods_receipt_lines r
         JOIN goods_receipts g ON g.id = r.goods_receipt_id
         JOIN purchase_order_lines o
           ON o.purchase_order_id = r.purchase_order_id AND o.line_no = r.order_line_no
         LEFT JOIN goods_receipt_line_costs c
           ON c.goods_receipt_id = r.goods_receipt_id AND c.line_no = r.line_no
         WHERE r.goods_receipt_id = ANY($1) ORDER BY r.goods_receipt_id, r.line_no"
    )))
    .bind(receipts)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut lines: BTreeMap<Uuid, Vec<ReceiptLine>> = BTreeMap::new();
    for row in &rows {
        let receipt: Uuid = row.try_get("goods_receipt_id").map_err(db)?;
        lines.entry(receipt).or_default().push(line_row(row)?);
    }
    Ok(lines)
}

async fn load_charges(
    conn: &mut PgConnection,
    receipts: &[Uuid],
) -> AppResult<BTreeMap<Uuid, Vec<LandedCharge>>> {
    let rows = sqlx::query(
        "SELECT goods_receipt_id, kind::text AS kind, amount::text AS amount, description,
                vat_amount::text AS vat_amount
         FROM goods_receipt_charges
         WHERE goods_receipt_id = ANY($1) ORDER BY goods_receipt_id, charge_no",
    )
    .bind(receipts)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut charges: BTreeMap<Uuid, Vec<LandedCharge>> = BTreeMap::new();
    for row in &rows {
        let receipt: Uuid = row.try_get("goods_receipt_id").map_err(db)?;
        let kind: String = row.try_get("kind").map_err(db)?;
        let amount: String = row.try_get("amount").map_err(db)?;
        let vat: Option<String> = row.try_get("vat_amount").map_err(db)?;
        charges.entry(receipt).or_default().push(LandedCharge {
            kind: kind.parse().map_err(AppError::internal)?,
            amount: Decimal::from_str_exact(&amount).map_err(AppError::internal)?,
            description: row.try_get("description").map_err(db)?,
            vat_amount: vat
                .map(|v| Decimal::from_str_exact(&v))
                .transpose()
                .map_err(AppError::internal)?,
        });
    }
    Ok(charges)
}

async fn write_charges(
    conn: &mut PgConnection,
    org: OrganizationId,
    receipt: Uuid,
    charges: &[LandedCharge],
) -> AppResult<()> {
    sqlx::query("DELETE FROM goods_receipt_charges WHERE goods_receipt_id = $1")
        .bind(receipt)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    for (i, c) in charges.iter().enumerate() {
        sqlx::query(
            "INSERT INTO goods_receipt_charges
                (goods_receipt_id, charge_no, organization_id, kind, amount, description,
                 vat_amount)
             VALUES ($1, $2, $3, $4::landed_cost_kind, $5::numeric, $6, $7::numeric)",
        )
        .bind(receipt)
        .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
        .bind(org.as_uuid())
        .bind(c.kind.as_str())
        .bind(c.amount.to_string())
        .bind(c.description.as_deref())
        .bind(c.vat_amount.map(|v| v.to_string()))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

pub(crate) async fn load_receipt(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: GoodsReceiptId,
    lock: bool,
) -> AppResult<Option<GoodsReceipt>> {
    let lock = if lock { " FOR UPDATE" } else { "" };
    let Some(row) = sqlx::query(AssertSqlSafe(format!(
        "SELECT {RECEIPT_COLUMNS} FROM goods_receipts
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
    let mut charges = load_charges(conn, &[id.as_uuid()]).await?;
    receipt_row(
        &row,
        lines.remove(&id.as_uuid()).unwrap_or_default(),
        charges.remove(&id.as_uuid()).unwrap_or_default(),
    )
    .map(Some)
}

fn not_receivable(order: &PurchaseOrder) -> AppError {
    AppError::InvalidState(format!(
        "only an issued purchase order receives goods; order {} is {}",
        order.number, order.status
    ))
}

fn over_receipt(i: usize, order_line: i16, e: OverReceipt) -> AppError {
    AppError::Precondition {
        code: "OVER_RECEIPT",
        message: format!(
            "line {i}: order line {order_line} ordered {}, {} already received; {} more is \
             too many (bonus goes in bonus_quantity)",
            e.ordered, e.already, e.asked
        ),
    }
}

/// The location takes the goods: an active, non-transit location of the order's site.
async fn check_location(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
    location: LocationId,
) -> AppResult<()> {
    let row: Option<(Uuid, String, bool, String, bool)> = sqlx::query_as(
        "SELECT branch_id, location_type::text, active, zone_type,
                site_flag_on(branch_id, 'receiving_qa')
         FROM locations WHERE organization_id = $1 AND id = $2",
    )
    .bind(org.as_uuid())
    .bind(location.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    let bad = |message: &str| Err(AppError::field("location_id", message));
    match row {
        None => bad("no such location"),
        Some((branch, ..)) if branch != site.as_uuid() => {
            bad("not a location of the order's receiving site")
        }
        Some((_, _, false, ..)) => bad("the location is inactive"),
        Some((_, kind, ..)) if kind == "transit" => bad("goods are not received into transit"),
        Some((_, kind, ..)) if kind == "dispatch" => {
            bad("goods are not received into dispatch staging")
        }
        // Warehouse plan Phase 4: received stock waits in receiving, quarantine, the cold
        // room's quarantine shelf or unexpected goods (11.1 steps 1-2).
        Some((_, _, _, zone, true))
            if !matches!(zone.as_str(), "receiving" | "quarantine" | "cold" | "hold") =>
        {
            bad("at this site goods are received into a receiving, quarantine, cold or hold zone")
        }
        Some(_) => Ok(()),
    }
}

/// Not after today at the site.
async fn check_date(conn: &mut PgConnection, site: BranchId, received_on: Date) -> AppResult<()> {
    let today: Date = sqlx::query_scalar(
        "SELECT (now() AT TIME ZONE timezone)::date FROM branches WHERE id = $1",
    )
    .bind(site.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    if received_on > today {
        return Err(AppError::field(
            "received_on",
            format!("is after today ({today}) at the receiving site"),
        ));
    }
    Ok(())
}

/// Each line names a line of `order`, and with the receipts already posted nothing goes past
/// what was ordered.
fn check_lines(order: &PurchaseOrder, lines: &[NewReceiptLine]) -> AppResult<()> {
    let mut asked: BTreeMap<i16, i64> = BTreeMap::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(ordered) = order.lines.iter().find(|l| l.line_no == line.order_line_no) else {
            return Err(AppError::field(
                format!("lines[{i}].order_line_no"),
                format!("order {} has no line {}", order.number, line.order_line_no),
            ));
        };
        let total = asked.entry(line.order_line_no).or_default();
        *total = total.saturating_add(line.quantity);
        receive(ordered.quantity, ordered.received_quantity, *total)
            .map_err(|e| over_receipt(i, line.order_line_no, e))?;
    }
    Ok(())
}

async fn write_lines(
    conn: &mut PgConnection,
    org: OrganizationId,
    receipt: Uuid,
    order: PurchaseOrderId,
    lines: &[NewReceiptLine],
) -> AppResult<()> {
    sqlx::query("DELETE FROM goods_receipt_lines WHERE goods_receipt_id = $1")
        .bind(receipt)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    for (i, l) in lines.iter().enumerate() {
        sqlx::query(
            "INSERT INTO goods_receipt_lines
                (goods_receipt_id, line_no, organization_id, purchase_order_id, order_line_no,
                 quantity, bonus_quantity, lot_number, expires_on, expiry_precision,
                 manufactured_on, unit_price)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::expiry_precision, $11,
                 $12::numeric)",
        )
        .bind(receipt)
        .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
        .bind(org.as_uuid())
        .bind(order.as_uuid())
        .bind(l.order_line_no)
        .bind(l.quantity)
        .bind(l.bonus_quantity)
        .bind(l.lot_number.as_str())
        .bind(l.expiry.expires_on)
        .bind(l.expiry.precision.as_str())
        .bind(l.manufactured_on)
        .bind(l.unit_price.map(|p| p.to_string()))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

fn duplicate_document(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((c, name)) if c == UNIQUE_VIOLATION && name == "goods_receipts_document_unique" => {
            AppError::Duplicate {
                code: "DUPLICATE_DOCUMENT",
                message: "this supplier document is already recorded against the order".into(),
            }
        }
        _ => db(e),
    }
}

fn receipt_audit(r: &GoodsReceipt) -> serde_json::Value {
    json!({
        "number": r.number, "purchase_order_id": r.purchase_order_id,
        "location_id": r.location_id, "supplier_document": r.supplier_document,
        "received_on": r.received_on.to_string(), "notes": r.notes, "status": r.status,
        "lines": r.lines, "landed_costs": r.landed_costs, "version": r.version,
    })
}

/// `quantity` of `unit` in the SKU's base units, converted as the ledger will.
pub(crate) async fn to_base(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
    unit: &UnitCode,
    quantity: i64,
) -> AppResult<i64> {
    let base_unit: String =
        sqlx::query_scalar("SELECT base_unit FROM skus WHERE organization_id = $1 AND id = $2")
            .bind(org.as_uuid())
            .bind(sku.as_uuid())
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
    let approved = super::catalogue::approved_uom(conn, org, sku, unit.as_str())
        .await?
        .map(|uom| ApprovedUnit {
            base_unit: base_unit.clone(),
            uom,
        });
    let factor = line_factor(
        0,
        PostingKind::BucketMove,
        &base_unit,
        unit.as_str(),
        approved.as_ref(),
        quantity.unsigned_abs(),
    )
    .map_err(decision_field)?;
    i64::try_from(factor.base_quantity).map_err(AppError::internal)
}

/// One quality decision inside the caller's transaction, the receipt locked: the checks, the
/// bucket move out of quarantine or hold, the decision row and its audit event. `review` is
/// the review a second person confirms (warehouse Phase 4).
pub(crate) async fn decide_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    receipt: &GoodsReceipt,
    new: &NewQualityDecision,
    review: Option<QualityReviewId>,
) -> AppResult<QualityDecision> {
    let org = meta.organization_id;
    if receipt.status != ReceiptStatus::Posted {
        return Err(AppError::InvalidState(format!(
            "goods receipt {} is not posted; only posted stock is in quarantine",
            receipt.number
        )));
    }
    // Receiving clerk records, verifier checks (ADR 0013 §4); whoever drafted it too (D22).
    if receipt.posted_by == Some(user) || receipt.created_by == user {
        return Err(AppError::SelfApproval);
    }
    let line = receipt
        .lines
        .iter()
        .find(|l| l.line_no == new.line_no)
        .ok_or(AppError::NotFound("goods receipt line"))?;
    let batch = line
        .batch_id
        .ok_or_else(|| AppError::internal("a posted receipt line has no batch"))?;
    if new.bucket == StockBucket::Expired {
        let expired: Option<bool> = sqlx::query_scalar("SELECT batch_expired($1, $2)")
            .bind(batch.as_uuid())
            .bind(receipt.branch_id.as_uuid())
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
        if expired != Some(true) {
            return Err(AppError::field(
                "bucket",
                "the batch has not expired at this site; hold it as damaged",
            ));
        }
    }
    // Converted as the ledger will, so a line with too little left is refused as such.
    let base = to_base(conn, org, line.sku_id, &new.unit, new.quantity).await?;
    match new.from_bucket {
        StockBucket::OnHold => {
            decide(line.on_hold_base_quantity, 0, base).map_err(|e| AppError::Precondition {
                code: "OVER_RELEASE",
                message: format!(
                    "receipt line {} has {} base units on hold; {} is too many",
                    line.line_no, e.received, e.asked
                ),
            })?;
        }
        _ => {
            let decided = line.received_base_quantity - line.in_quarantine_base_quantity;
            decide(line.received_base_quantity, decided, base)
                .map_err(|e| over_decision(line.line_no, e))?;
        }
    }
    let id = QualityDecisionId::new();
    let move_line = |bucket: StockBucket, quantity: i64| PostingLine {
        location_id: receipt.location_id,
        sku_id: line.sku_id,
        batch: BatchRef::Id(batch),
        bucket,
        quantity,
        unit: new.unit.clone(),
    };
    let posting = NewPosting {
        site: receipt.branch_id,
        kind: PostingKind::BucketMove,
        source: PostingSource {
            kind: DECISION_SOURCE.into(),
            id: id.as_uuid(),
        },
        reason: new.reason.clone(),
        lines: vec![
            move_line(new.from_bucket, -new.quantity),
            move_line(new.bucket, new.quantity),
        ],
    };
    validate(&posting).map_err(decision_field)?;
    let posted = post_in(&mut *conn, meta, user, &posting)
        .await
        .map_err(decision_field)?;
    let moved = posted
        .lines
        .iter()
        .find(|l| l.bucket == new.from_bucket)
        .map(|l| -l.quantity);
    if moved != Some(base) {
        return Err(AppError::internal(
            "the ledger converted a decision differently",
        ));
    }
    sqlx::query(
        "INSERT INTO quality_decisions (id, organization_id, branch_id, goods_receipt_id,
             receipt_line_no, outcome, from_bucket, bucket, quantity, unit_code, base_quantity,
             reason, posting_id, decided_by, review_id)
         VALUES ($1, $2, $3, $4, $5, $6::quality_outcome, $7::stock_bucket, $8::stock_bucket,
             $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(id.as_uuid())
    .bind(org.as_uuid())
    .bind(receipt.branch_id.as_uuid())
    .bind(receipt.id.as_uuid())
    .bind(line.line_no)
    .bind(new.outcome.as_str())
    .bind(new.from_bucket.as_str())
    .bind(new.bucket.as_str())
    .bind(new.quantity)
    .bind(new.unit.as_str())
    .bind(base)
    .bind(new.reason.as_deref())
    .bind(posted.id.as_uuid())
    .bind(user.as_uuid())
    .bind(review.map(|r| r.as_uuid()))
    .execute(&mut *conn)
    .await
    .map_err(|e| match constraint(&e) {
        Some((_, name)) if name.ends_with("_not_receiver") || name.ends_with("_two_people") => {
            AppError::SelfApproval
        }
        _ => db(e),
    })?;
    let decision = sqlx::query(AssertSqlSafe(format!(
        "SELECT {DECISION_COLUMNS} FROM quality_decisions WHERE id = $1"
    )))
    .bind(id.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)
    .and_then(|row| decision_row(&row))?;
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: match new.outcome {
                QualityOutcome::Release => "inventory.quality.released",
                QualityOutcome::Hold => "inventory.quality.held",
                QualityOutcome::Reject => "inventory.quality.rejected",
            },
            object_type: "goods_receipt",
            object_id: Some(receipt.id.as_uuid()),
            reason: new.reason.as_deref(),
            changes: json!({
                "decision_id": id, "receipt_line_no": line.line_no,
                "from_bucket": new.from_bucket.as_str(),
                "bucket": new.bucket.as_str(), "quantity": new.quantity,
                "unit_code": new.unit.as_str(), "base_quantity": base,
                "posting_id": posted.id, "site_seq": posted.site_seq,
                "review_id": review,
            }),
        },
    )
    .await?;
    Ok(decision)
}

impl GoodsReceiptStore for PgDirectory {
    async fn create_receipt(
        &self,
        meta: &CommandMeta,
        new: &NewGoodsReceipt,
    ) -> AppResult<GoodsReceipt> {
        const SCOPE: &str = "procurement.goods_receipt.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(receipt) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(receipt);
        }
        let order = load_order(&mut tx, org, new.order, false)
            .await?
            .ok_or(AppError::NotFound("purchase order"))?;
        if !can_receive(order.status) {
            return Err(not_receivable(&order));
        }
        check_location(&mut tx, org, order.branch_id, new.location).await?;
        check_date(&mut tx, order.branch_id, new.received_on).await?;
        check_lines(&order, &new.lines)?;
        let number: i64 = sqlx::query_scalar(
            "INSERT INTO goods_receipt_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = goods_receipt_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = GoodsReceiptId::new();
        sqlx::query(
            "INSERT INTO goods_receipts (id, organization_id, number, purchase_order_id,
                 branch_id, location_id, supplier_document, received_on, notes, created_by,
                 updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $10)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(number)
        .bind(order.id.as_uuid())
        .bind(order.branch_id.as_uuid())
        .bind(new.location.as_uuid())
        .bind(&new.supplier_document)
        .bind(new.received_on)
        .bind(new.notes.as_deref())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(duplicate_document)?;
        write_lines(&mut tx, org, id.as_uuid(), order.id, &new.lines).await?;
        write_charges(&mut tx, org, id.as_uuid(), &new.landed_costs).await?;
        let receipt = load_receipt(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("goods receipt vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.goods_receipt.created",
                object_type: "goods_receipt",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"after": receipt_audit(&receipt)}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &receipt).await?;
        tx.commit().await.map_err(db)?;
        Ok(receipt)
    }

    async fn update_receipt(
        &self,
        meta: &CommandMeta,
        id: GoodsReceiptId,
        expected_version: i32,
        changes: &ReceiptChanges,
    ) -> AppResult<GoodsReceipt> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before = load_receipt(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("goods receipt"))?;
        check_version(before.version, expected_version)?;
        if before.status != ReceiptStatus::Draft {
            return Err(AppError::InvalidState(
                "a posted goods receipt never changes".into(),
            ));
        }
        let order = load_order(&mut tx, org, before.purchase_order_id, false)
            .await?
            .ok_or_else(|| AppError::internal("a receipt's order vanished"))?;
        if let Some(location) = changes.location {
            check_location(&mut tx, org, before.branch_id, location).await?;
        }
        if let Some(day) = changes.received_on {
            check_date(&mut tx, before.branch_id, day).await?;
        }
        if let Some(lines) = &changes.lines {
            check_lines(&order, lines)?;
            write_lines(&mut tx, org, id.as_uuid(), order.id, lines).await?;
        }
        if let Some(charges) = &changes.landed_costs {
            write_charges(&mut tx, org, id.as_uuid(), charges).await?;
        }
        sqlx::query(
            "UPDATE goods_receipts SET
                location_id = COALESCE($3, location_id),
                supplier_document = COALESCE($4, supplier_document),
                received_on = COALESCE($5, received_on),
                notes = CASE WHEN $6 THEN $7 ELSE notes END,
                version = version + 1, updated_by = $8, updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(changes.location.map(|l| l.as_uuid()))
        .bind(changes.supplier_document.as_deref())
        .bind(changes.received_on)
        .bind(changes.notes.is_some())
        .bind(changes.notes.clone().flatten())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(duplicate_document)?;
        let after = load_receipt(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("goods receipt vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.goods_receipt.updated",
                object_type: "goods_receipt",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"before": receipt_audit(&before), "after": receipt_audit(&after)}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn post_receipt(
        &self,
        meta: &CommandMeta,
        id: GoodsReceiptId,
    ) -> AppResult<GoodsReceipt> {
        const SCOPE: &str = "procurement.goods_receipt.post";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(receipt) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(receipt);
        }
        let receipt = load_receipt(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("goods receipt"))?;
        if receipt.status != ReceiptStatus::Draft {
            return Err(AppError::InvalidState(format!(
                "goods receipt {} is already posted",
                receipt.number
            )));
        }
        // The order's lock serializes receipts, closes and cancels of one order.
        let order = load_order(&mut tx, org, receipt.purchase_order_id, true)
            .await?
            .ok_or_else(|| AppError::internal("a receipt's order vanished"))?;
        if !can_receive(order.status) {
            return Err(not_receivable(&order));
        }
        check_location(&mut tx, org, order.branch_id, receipt.location_id).await?;
        check_date(&mut tx, order.branch_id, receipt.received_on).await?;
        let prices = line_prices(&receipt, &order)?;

        let mut lines = Vec::with_capacity(receipt.lines.len());
        let mut received: BTreeMap<i16, (i64, i64)> = BTreeMap::new();
        for (i, line) in receipt.lines.iter().enumerate() {
            let ordered = order
                .lines
                .iter()
                .find(|l| l.line_no == line.order_line_no)
                .ok_or_else(|| AppError::internal("a receipt line's order line vanished"))?;
            // The ledger converts with the unit's approved version; it must be the one ordered.
            let current =
                super::catalogue::approved_uom(&mut tx, org, ordered.sku_id, &ordered.unit_code)
                    .await?;
            if current.map(|u| u.id) != Some(ordered.sku_uom_id) {
                return Err(AppError::Precondition {
                    code: "UNIT_CHANGED",
                    message: format!(
                        "line {i}: the `{}` of order line {} changed since it was ordered; \
                         ask procurement to resolve the order",
                        ordered.unit_code, ordered.line_no
                    ),
                });
            }
            let (got, bonus) = received
                .entry(line.order_line_no)
                .or_insert((ordered.received_quantity, ordered.bonus_quantity));
            let asked = *got - ordered.received_quantity + line.quantity;
            *got = receive(ordered.quantity, ordered.received_quantity, asked)
                .map_err(|e| over_receipt(i, line.order_line_no, e))?;
            *bonus += line.bonus_quantity;
            lines.push(PostingLine {
                location_id: receipt.location_id,
                sku_id: ordered.sku_id,
                batch: BatchRef::Lot {
                    lot_number: LotNumber::parse(&line.lot_number)
                        .map_err(|e| AppError::internal(e.message))?,
                    expiry: stored_expiry(line.expires_on, line.expiry_precision),
                    manufactured_on: line.manufactured_on,
                },
                // Everything received waits in quarantine for release (BD-09).
                bucket: StockBucket::Quarantine,
                quantity: line.quantity + line.bonus_quantity,
                unit: UnitCode::parse("unit_code", &ordered.unit_code)
                    .map_err(AppError::internal)?,
            });
        }
        let posting = NewPosting {
            site: order.branch_id,
            kind: PostingKind::Receipt,
            source: PostingSource {
                kind: RECEIPT_SOURCE.into(),
                id: id.as_uuid(),
            },
            reason: None,
            lines,
        };
        validate(&posting)?;
        let posted = post_in(&mut tx, meta, user, &posting).await?;

        for (line_no, (got, bonus)) in &received {
            sqlx::query(
                "UPDATE purchase_order_lines SET received_quantity = $3, bonus_quantity = $4
                 WHERE purchase_order_id = $1 AND line_no = $2",
            )
            .bind(order.id.as_uuid())
            .bind(line_no)
            .bind(got)
            .bind(bonus)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        let after: Vec<(i64, i64)> = order
            .lines
            .iter()
            .map(|l| {
                let got = received
                    .get(&l.line_no)
                    .map_or(l.received_quantity, |r| r.0);
                (l.quantity, got)
            })
            .collect();
        let status = status_after_receipt(&after);
        sqlx::query(
            "UPDATE purchase_orders SET status = $3::purchase_order_status,
                 version = version + 1, updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(order.id.as_uuid())
        .bind(status.as_str())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        for (line, entry) in receipt.lines.iter().zip(&posted.lines) {
            sqlx::query(
                "UPDATE goods_receipt_lines SET batch_id = $3
                 WHERE goods_receipt_id = $1 AND line_no = $2",
            )
            .bind(id.as_uuid())
            .bind(line.line_no)
            .bind(entry.batch.id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        // Costed while still a draft: line costs are written once, by the posting.
        cost_receipt(&mut tx, meta, user, &receipt, &prices, &posted).await?;
        super::receiving_qa::before_post(&mut tx, user, &receipt).await?;
        sqlx::query(
            "UPDATE goods_receipts SET status = 'posted', posting_id = $3, posted_by = $4,
                 posted_at = now(), version = version + 1, updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(posted.id.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = load_receipt(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("goods receipt vanished"))?;
        super::receiving_qa::after_post(&mut tx, meta, user, &after).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.goods_receipt.posted",
                object_type: "goods_receipt",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({
                    "number": after.number, "posting_id": posted.id,
                    "site_seq": posted.site_seq, "order_status": status,
                }),
            },
        )
        .await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.purchase_order.received",
                object_type: "purchase_order",
                object_id: Some(order.id.as_uuid()),
                reason: None,
                changes: json!({
                    "from": order.status, "to": status, "goods_receipt_id": id,
                    "lines": received.iter().map(|(n, (got, bonus))| json!({
                        "line_no": n, "received_quantity": got, "bonus_quantity": bonus,
                    })).collect::<Vec<_>>(),
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        commit_ledger(tx).await?;
        Ok(after)
    }

    async fn get_receipt(
        &self,
        organization: OrganizationId,
        id: GoodsReceiptId,
    ) -> AppResult<Option<GoodsReceipt>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_receipt(&mut conn, organization, id, false).await
    }

    async fn list_receipts(
        &self,
        organization: OrganizationId,
        filter: &ReceiptFilter,
        page: Page,
    ) -> AppResult<Paged<GoodsReceipt>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {RECEIPT_COLUMNS} FROM goods_receipts g
             WHERE organization_id = $1
               AND ($2::uuid IS NULL OR purchase_order_id = $2)
               AND ($3::goods_receipt_status IS NULL OR status = $3::goods_receipt_status)
               AND ($4::uuid IS NULL OR branch_id = $4)
               AND ($5::uuid IS NULL
                    OR number < (SELECT number FROM goods_receipts
                                 WHERE organization_id = $1 AND id = $5))
               AND ($7::boolean IS NULL OR (status = 'posted' AND $7 = EXISTS (
                    SELECT 1 FROM (SELECT {LINE_QUALITY} FROM goods_receipt_lines r
                                   WHERE r.goods_receipt_id = g.id) q
                    WHERE q.in_quarantine_base_quantity > 0 OR q.on_hold_base_quantity > 0)))
             ORDER BY number DESC LIMIT $6"
        )))
        .bind(organization.as_uuid())
        .bind(filter.order.map(|o| o.as_uuid()))
        .bind(filter.status.map(ReceiptStatus::as_str))
        .bind(filter.branch.map(|b| b.as_uuid()))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .bind(filter.awaiting_release)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let shown = &rows[..rows.len().min(page.limit as usize)];
        let ids = shown
            .iter()
            .map(|r| r.try_get("id").map_err(db))
            .collect::<AppResult<Vec<Uuid>>>()?;
        let mut lines = load_lines(&mut conn, &ids).await?;
        let mut charges = load_charges(&mut conn, &ids).await?;
        let items = shown
            .iter()
            .zip(&ids)
            .map(|(row, id)| {
                receipt_row(
                    row,
                    lines.remove(id).unwrap_or_default(),
                    charges.remove(id).unwrap_or_default(),
                )
            })
            .collect::<AppResult<Vec<_>>>()?;
        let next_cursor = (rows.len() > page.limit as usize)
            .then(|| items.last().map(|r: &GoodsReceipt| r.id.as_uuid()))
            .flatten();
        Ok(Paged { items, next_cursor })
    }

    async fn decide_quality(
        &self,
        meta: &CommandMeta,
        new: &NewQualityDecision,
    ) -> AppResult<QualityDecision> {
        const SCOPE: &str = "procurement.quality_decision.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(decision) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(decision);
        }
        // The receipt's lock takes decisions on it one at a time.
        let receipt = load_receipt(&mut tx, org, new.receipt, true)
            .await?
            .ok_or(AppError::NotFound("goods receipt"))?;
        if new.outcome != QualityOutcome::Hold
            && super::receiving_qa::flag_on(&mut tx, receipt.branch_id).await?
        {
            return Err(AppError::Precondition {
                code: "SECOND_PERSON_REQUIRED",
                message: "at this site a release or rejection is signed with the QA checklist \
                          and confirmed by a second person"
                    .into(),
            });
        }
        let decision = decide_in(&mut tx, meta, user, &receipt, new, None).await?;
        complete(&mut tx, meta, SCOPE, &decision).await?;
        commit_ledger(tx).await?;
        Ok(decision)
    }

    async fn list_decisions(
        &self,
        organization: OrganizationId,
        receipt: GoodsReceiptId,
    ) -> AppResult<Vec<QualityDecision>> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {DECISION_COLUMNS} FROM quality_decisions
             WHERE organization_id = $1 AND goods_receipt_id = $2
             ORDER BY decided_at, id"
        )))
        .bind(organization.as_uuid())
        .bind(receipt.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(decision_row).collect()
    }
}
