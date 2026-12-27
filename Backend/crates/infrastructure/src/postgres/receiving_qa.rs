//! Receiving, quarantine and QA store (warehouse plan Phase 4). The migration `receiving_qa`
//! holds the same rules: two people for a release or rejection at a site with the flag, the
//! checklist and the cold logger, the controlled count, the zones and the status changes.

use std::collections::BTreeMap;

use medina_application::context::CommandMeta;
use medina_application::ports::receiving::{GoodsReceipt, NewQualityDecision};
use medina_application::ports::receiving_qa::{
    ExceptionFilter, HandlingUnit, HandlingUnitContent, LineProduct, NewQualityReview,
    NewReceivingException, QualityReview, QueueLine, ReceiptWitness, ReceiveScan,
    ReceiveScanResult, ReceivingException, ReceivingQaStore, ReviewClose, ReviewFilter,
    SignedChecklist,
};
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::StockBucket;
use medina_domain::procurement::quality::QualityOutcome;
use medina_domain::procurement::receipt::ReceiptStatus;
use medina_domain::procurement::receiving_qa::{
    ExceptionKind, ExceptionResolution, HandlingUnitKind, release_allowed, scanned_quantity,
    short_dated,
};
use medina_domain::scanning::{ScannedCode, classify, pack_fields};
use medina_domain::shared::ids::{
    BranchId, GoodsReceiptId, HandlingUnitId, LocationId, OrganizationId, PurchaseOrderId,
    QualityDecisionId, QualityReviewId, ReceivingExceptionId, SkuId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::inventory::commit_ledger;
use super::purchase_orders::load_order;
use super::receiving::{LINE_QUALITY, decide_in, load_receipt, to_base};
use super::scanning::{barcode_sku, scan_site};
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("receiving is done by a signed-in person".into()))
}

/// Whether the site runs the Phase 4 flow.
pub(crate) async fn flag_on(conn: &mut PgConnection, site: BranchId) -> AppResult<bool> {
    sqlx::query_scalar("SELECT site_flag_on($1, 'receiving_qa')")
        .bind(site.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)
}

/// Database refusals of this module, in the API's words.
fn refused(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, name)) if name.ends_with("_not_receiver") || name.ends_with("_two_people") => {
            AppError::SelfApproval
        }
        Some((_, name)) if name == "quality_reviews_checklist" => AppError::Precondition {
            code: "CHECKLIST_INCOMPLETE",
            message: "a release passes every check of the list".into(),
        },
        Some((_, name)) if name == "quality_reviews_cold_logger" => AppError::Precondition {
            code: "COLD_LOGGER_REQUIRED",
            message: "a cold-chain delivery is released only with a passed temperature logger"
                .into(),
        },
        Some((_, name)) if name == "quality_reviews_short_expiry" => AppError::Precondition {
            code: "SHORT_EXPIRY_OPEN",
            message: "a short-dated lot is released only once buying accepts it".into(),
        },
        Some((code, name)) if code == UNIQUE_VIOLATION && name == "quality_reviews_one_pending" => {
            AppError::Precondition {
                code: "REVIEW_PENDING",
                message: "a review of this line already waits for a second person".into(),
            }
        }
        Some((_, name)) if name == "goods_receipts_controlled_witness" => controlled_count(),
        _ => db(e),
    }
}

fn controlled_count() -> AppError {
    AppError::Precondition {
        code: "CONTROLLED_COUNT_NEEDED",
        message: "a controlled delivery is counted by a second person, who neither drafted nor \
                  posts the receipt, on the draft as it stands"
            .into(),
    }
}

/// Whether a receipt line's product is cold-chain, and controlled.
async fn line_product(
    conn: &mut PgConnection,
    receipt: GoodsReceiptId,
    line: i16,
) -> AppResult<(bool, bool)> {
    let row: Option<(Option<bool>, Option<bool>)> =
        sqlx::query_as("SELECT cold, controlled FROM receipt_line_product($1, $2)")
            .bind(receipt.as_uuid())
            .bind(line)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?;
    let (cold, controlled) = row.unwrap_or_default();
    Ok((cold.unwrap_or(false), controlled.unwrap_or(false)))
}

// ---- Posting hooks ---------------------------------------------------------------------

/// Before a receipt posts: at a site with the flag, a controlled delivery has its second
/// count on this draft; pallets hold no more of a lot than the receipt has.
pub(crate) async fn before_post(
    conn: &mut PgConnection,
    user: UserId,
    receipt: &GoodsReceipt,
) -> AppResult<()> {
    if flag_on(conn, receipt.branch_id).await? {
        let mut controlled = false;
        for line in &receipt.lines {
            controlled |= line_product(conn, receipt.id, line.line_no).await?.1;
        }
        if controlled {
            let ok: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM goods_receipt_witnesses
                                WHERE goods_receipt_id = $1 AND receipt_version = $2
                                  AND witnessed_by NOT IN ($3, $4))",
            )
            .bind(receipt.id.as_uuid())
            .bind(receipt.version)
            .bind(user.as_uuid())
            .bind(receipt.created_by.as_uuid())
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
            if !ok {
                return Err(controlled_count());
            }
        }
    }
    let over: Option<(i16, String)> = sqlx::query_as(
        "SELECT p.order_line_no, p.lot
         FROM (SELECT c.order_line_no, batch_lot_key(c.lot_number) AS lot_key,
                      min(c.lot_number) AS lot, sum(c.quantity) AS quantity
               FROM handling_unit_contents c
               JOIN handling_units h ON h.id = c.handling_unit_id
               WHERE h.goods_receipt_id = $1
               GROUP BY c.order_line_no, batch_lot_key(c.lot_number)) p
         WHERE p.quantity > COALESCE((
             SELECT sum(r.quantity + r.bonus_quantity) FROM goods_receipt_lines r
             WHERE r.goods_receipt_id = $1 AND r.order_line_no = p.order_line_no
               AND batch_lot_key(r.lot_number) = p.lot_key), 0)
         LIMIT 1",
    )
    .bind(receipt.id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    if let Some((order_line, lot)) = over {
        return Err(AppError::Precondition {
            code: "PALLET_CONTENTS_MISMATCH",
            message: format!(
                "the pallets hold more of order line {order_line}, lot {lot}, than the receipt \
                 lines; correct the lines or the pallets"
            ),
        });
    }
    Ok(())
}

/// After a receipt posts: its pallets are received where the receipt put the goods; at a
/// site with the flag, short-dated lots wait for buying (plan 11.6).
pub(crate) async fn after_post(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    receipt: &GoodsReceipt,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE handling_units SET status = 'received', location_id = $2,
             version = version + 1, updated_at = now()
         WHERE goods_receipt_id = $1 AND status = 'receiving'",
    )
    .bind(receipt.id.as_uuid())
    .bind(receipt.location_id.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    if !flag_on(conn, receipt.branch_id).await? {
        return Ok(());
    }
    let warn: Vec<i32> = sqlx::query_scalar(
        "SELECT expiry_warn_days FROM organization_compliance WHERE organization_id = $1",
    )
    .bind(meta.organization_id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .unwrap_or_else(|| vec![180, 90, 30]);
    for line in &receipt.lines {
        if !short_dated(line.expires_on, receipt.received_on, &warn) {
            continue;
        }
        let id = ReceivingExceptionId::new();
        sqlx::query(
            "INSERT INTO receiving_exceptions (id, organization_id, branch_id, purchase_order_id,
                 goods_receipt_id, receipt_line_no, kind, sku_id, lot_number, expires_on,
                 quantity, unit_code, note, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, 'short_expiry', $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(id.as_uuid())
        .bind(meta.organization_id.as_uuid())
        .bind(receipt.branch_id.as_uuid())
        .bind(receipt.purchase_order_id.as_uuid())
        .bind(receipt.id.as_uuid())
        .bind(line.line_no)
        .bind(line.sku_id.as_uuid())
        .bind(&line.lot_number)
        .bind(line.expires_on)
        .bind((line.quantity + line.bonus_quantity).max(1))
        .bind(&line.unit_code)
        .bind(format!(
            "expires {}: less shelf life than the {} days accepted",
            line.expires_on,
            warn.iter().max().copied().unwrap_or_default()
        ))
        .bind(user.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
        audit_meta(
            conn,
            meta,
            AuditEntry {
                action: "procurement.receiving_exception.reported",
                object_type: "receiving_exception",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({
                    "kind": "short_expiry", "goods_receipt_id": receipt.id,
                    "receipt_line_no": line.line_no, "expires_on": line.expires_on.to_string(),
                }),
            },
        )
        .await?;
    }
    Ok(())
}

// ---- Rows ------------------------------------------------------------------------------

const REVIEW_SELECT: &str = "
    SELECT v.id, v.branch_id, v.goods_receipt_id, g.number AS receipt_number,
           v.receipt_line_no, o.sku_id, r.lot_number, v.outcome::text AS outcome,
           v.from_bucket::text AS from_bucket, v.quantity, v.unit_code, v.base_quantity,
           v.reason, v.damage_ok, v.paperwork_ok, v.supplier_licence_ok, v.recall_checked,
           v.cold_logger, v.cold_reading, v.status, v.reviewed_by, v.reviewed_at, v.closed_by,
           v.closed_at, v.close_note, v.decision_id, v.version
    FROM quality_reviews v
    JOIN goods_receipts g ON g.id = v.goods_receipt_id
    JOIN goods_receipt_lines r
      ON r.goods_receipt_id = v.goods_receipt_id AND r.line_no = v.receipt_line_no
    JOIN purchase_order_lines o
      ON o.purchase_order_id = r.purchase_order_id AND o.line_no = r.order_line_no
    WHERE v.organization_id = $1";

fn review_row(r: &PgRow) -> AppResult<QualityReview> {
    let outcome: String = r.try_get("outcome").map_err(db)?;
    let from: String = r.try_get("from_bucket").map_err(db)?;
    let status: String = r.try_get("status").map_err(db)?;
    let closed_by: Option<Uuid> = r.try_get("closed_by").map_err(db)?;
    let decision: Option<Uuid> = r.try_get("decision_id").map_err(db)?;
    Ok(QualityReview {
        id: QualityReviewId::from_uuid(r.try_get("id").map_err(db)?),
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        goods_receipt_id: GoodsReceiptId::from_uuid(r.try_get("goods_receipt_id").map_err(db)?),
        receipt_number: r.try_get("receipt_number").map_err(db)?,
        receipt_line_no: r.try_get("receipt_line_no").map_err(db)?,
        sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
        lot_number: r.try_get("lot_number").map_err(db)?,
        outcome: outcome.parse().map_err(AppError::internal)?,
        from_bucket: from.parse().map_err(AppError::internal)?,
        quantity: r.try_get("quantity").map_err(db)?,
        unit_code: r.try_get("unit_code").map_err(db)?,
        base_quantity: r.try_get("base_quantity").map_err(db)?,
        reason: r.try_get("reason").map_err(db)?,
        checklist: SignedChecklist {
            damage_ok: r.try_get("damage_ok").map_err(db)?,
            paperwork_ok: r.try_get("paperwork_ok").map_err(db)?,
            supplier_licence_ok: r.try_get("supplier_licence_ok").map_err(db)?,
            recall_checked: r.try_get("recall_checked").map_err(db)?,
            cold_logger: r.try_get("cold_logger").map_err(db)?,
            cold_reading: r.try_get("cold_reading").map_err(db)?,
        },
        status: status.parse().map_err(AppError::internal)?,
        reviewed_by: UserId::from_uuid(r.try_get("reviewed_by").map_err(db)?),
        reviewed_at: r.try_get("reviewed_at").map_err(db)?,
        closed_by: closed_by.map(UserId::from_uuid),
        closed_at: r.try_get("closed_at").map_err(db)?,
        close_note: r.try_get("close_note").map_err(db)?,
        decision_id: decision.map(QualityDecisionId::from_uuid),
        version: r.try_get("version").map_err(db)?,
    })
}

async fn load_review(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: QualityReviewId,
) -> AppResult<Option<QualityReview>> {
    sqlx::query(AssertSqlSafe(format!("{REVIEW_SELECT} AND v.id = $2")))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .map(|r| review_row(&r))
        .transpose()
}

const EXCEPTION_COLUMNS: &str = "id, branch_id, purchase_order_id, goods_receipt_id, \
     receipt_line_no, kind, raw, gtin, sku_id, lot_number, expires_on, quantity, unit_code, \
     note, photo_ref, location_id, status, resolution, resolution_note, resolved_by, \
     resolved_at, created_by, created_at, version";

fn exception_row(r: &PgRow) -> AppResult<ReceivingException> {
    let kind: String = r.try_get("kind").map_err(db)?;
    let resolution: Option<String> = r.try_get("resolution").map_err(db)?;
    let receipt: Option<Uuid> = r.try_get("goods_receipt_id").map_err(db)?;
    let sku: Option<Uuid> = r.try_get("sku_id").map_err(db)?;
    let location: Option<Uuid> = r.try_get("location_id").map_err(db)?;
    let resolved_by: Option<Uuid> = r.try_get("resolved_by").map_err(db)?;
    Ok(ReceivingException {
        id: ReceivingExceptionId::from_uuid(r.try_get("id").map_err(db)?),
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        purchase_order_id: PurchaseOrderId::from_uuid(r.try_get("purchase_order_id").map_err(db)?),
        goods_receipt_id: receipt.map(GoodsReceiptId::from_uuid),
        receipt_line_no: r.try_get("receipt_line_no").map_err(db)?,
        kind: kind.parse().map_err(AppError::internal)?,
        raw: r.try_get("raw").map_err(db)?,
        gtin: r.try_get("gtin").map_err(db)?,
        sku_id: sku.map(SkuId::from_uuid),
        lot_number: r.try_get("lot_number").map_err(db)?,
        expires_on: r.try_get("expires_on").map_err(db)?,
        quantity: r.try_get("quantity").map_err(db)?,
        unit_code: r.try_get("unit_code").map_err(db)?,
        note: r.try_get("note").map_err(db)?,
        photo_ref: r.try_get("photo_ref").map_err(db)?,
        location_id: location.map(LocationId::from_uuid),
        status: r.try_get("status").map_err(db)?,
        resolution: resolution
            .map(|s| s.parse::<ExceptionResolution>())
            .transpose()
            .map_err(AppError::internal)?,
        resolution_note: r.try_get("resolution_note").map_err(db)?,
        resolved_by: resolved_by.map(UserId::from_uuid),
        resolved_at: r.try_get("resolved_at").map_err(db)?,
        created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
        created_at: r.try_get("created_at").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
    })
}

async fn load_exception(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: ReceivingExceptionId,
    lock: bool,
) -> AppResult<Option<ReceivingException>> {
    let lock = if lock { " FOR UPDATE" } else { "" };
    sqlx::query(AssertSqlSafe(format!(
        "SELECT {EXCEPTION_COLUMNS} FROM receiving_exceptions
         WHERE organization_id = $1 AND id = $2{lock}"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .map(|r| exception_row(&r))
    .transpose()
}

/// A raw exception row to insert.
struct Raised<'a> {
    branch: BranchId,
    order: PurchaseOrderId,
    receipt: Option<GoodsReceiptId>,
    line_no: Option<i16>,
    kind: ExceptionKind,
    raw: Option<&'a str>,
    gtin: Option<&'a str>,
    sku: Option<SkuId>,
    lot: Option<&'a str>,
    expires_on: Option<Date>,
    quantity: Option<i64>,
    unit_code: Option<&'a str>,
    note: Option<&'a str>,
    photo_ref: Option<&'a str>,
    location: Option<LocationId>,
}

async fn raise(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    x: &Raised<'_>,
) -> AppResult<ReceivingExceptionId> {
    let id = ReceivingExceptionId::new();
    sqlx::query(
        "INSERT INTO receiving_exceptions (id, organization_id, branch_id, purchase_order_id,
             goods_receipt_id, receipt_line_no, kind, raw, gtin, sku_id, lot_number, expires_on,
             quantity, unit_code, note, photo_ref, location_id, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)",
    )
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(x.branch.as_uuid())
    .bind(x.order.as_uuid())
    .bind(x.receipt.map(|r| r.as_uuid()))
    .bind(x.line_no)
    .bind(x.kind.as_str())
    .bind(x.raw)
    .bind(x.gtin)
    .bind(x.sku.map(|s| s.as_uuid()))
    .bind(x.lot)
    .bind(x.expires_on)
    .bind(x.quantity)
    .bind(x.unit_code)
    .bind(x.note)
    .bind(x.photo_ref)
    .bind(x.location.map(|l| l.as_uuid()))
    .bind(user.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(|e| match constraint(&e) {
        Some((_, name)) if name.contains("location") => {
            AppError::field("location_id", "is not a location of the receipt's site")
        }
        _ => db(e),
    })?;
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action: "procurement.receiving_exception.reported",
            object_type: "receiving_exception",
            object_id: Some(id.as_uuid()),
            reason: x.note,
            changes: json!({
                "kind": x.kind.as_str(), "goods_receipt_id": x.receipt,
                "receipt_line_no": x.line_no, "gtin": x.gtin, "lot": x.lot,
                "quantity": x.quantity,
            }),
        },
    )
    .await?;
    Ok(id)
}

async fn load_units(
    conn: &mut PgConnection,
    org: OrganizationId,
    receipt: GoodsReceiptId,
) -> AppResult<Vec<HandlingUnit>> {
    let rows = sqlx::query(
        "SELECT id, branch_id, sscc, kind, issuer, status, goods_receipt_id, location_id, version
         FROM handling_units WHERE organization_id = $1 AND goods_receipt_id = $2
         ORDER BY created_at, id",
    )
    .bind(org.as_uuid())
    .bind(receipt.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let ids: Vec<Uuid> = rows
        .iter()
        .map(|r| r.try_get("id").map_err(db))
        .collect::<AppResult<_>>()?;
    let contents = sqlx::query(
        "SELECT c.handling_unit_id, c.line_no, c.order_line_no, o.sku_id, o.unit_code,
                c.lot_number, c.expires_on, c.quantity, c.serials
         FROM handling_unit_contents c
         JOIN purchase_order_lines o
           ON o.purchase_order_id = c.purchase_order_id AND o.line_no = c.order_line_no
         WHERE c.handling_unit_id = ANY($1) ORDER BY c.handling_unit_id, c.line_no",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut by_unit: BTreeMap<Uuid, Vec<HandlingUnitContent>> = BTreeMap::new();
    for c in &contents {
        by_unit
            .entry(c.try_get("handling_unit_id").map_err(db)?)
            .or_default()
            .push(HandlingUnitContent {
                line_no: c.try_get("line_no").map_err(db)?,
                order_line_no: c.try_get("order_line_no").map_err(db)?,
                sku_id: SkuId::from_uuid(c.try_get("sku_id").map_err(db)?),
                unit_code: c.try_get("unit_code").map_err(db)?,
                lot_number: c.try_get("lot_number").map_err(db)?,
                expires_on: c.try_get("expires_on").map_err(db)?,
                quantity: c.try_get("quantity").map_err(db)?,
                serials: c.try_get("serials").map_err(db)?,
            });
    }
    rows.iter()
        .zip(ids)
        .map(|(r, id)| {
            let kind: String = r.try_get("kind").map_err(db)?;
            let receipt: Option<Uuid> = r.try_get("goods_receipt_id").map_err(db)?;
            let location: Option<Uuid> = r.try_get("location_id").map_err(db)?;
            Ok(HandlingUnit {
                id: HandlingUnitId::from_uuid(id),
                branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
                sscc: r.try_get("sscc").map_err(db)?,
                kind: kind.parse().map_err(AppError::internal)?,
                issuer: r.try_get("issuer").map_err(db)?,
                status: r.try_get("status").map_err(db)?,
                goods_receipt_id: receipt.map(GoodsReceiptId::from_uuid),
                location_id: location.map(LocationId::from_uuid),
                contents: by_unit.remove(&id).unwrap_or_default(),
                version: r.try_get("version").map_err(db)?,
            })
        })
        .collect()
}

/// A unit's size in base units: `(numerator, denominator)`; the base unit is `(1, 1)`.
async fn unit_ratio(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
    unit: &str,
) -> AppResult<Option<(i64, i64)>> {
    let base: String =
        sqlx::query_scalar("SELECT base_unit FROM skus WHERE organization_id = $1 AND id = $2")
            .bind(org.as_uuid())
            .bind(sku.as_uuid())
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
    if base == unit {
        return Ok(Some((1, 1)));
    }
    Ok(super::catalogue::approved_uom(conn, org, sku, unit)
        .await?
        .map(|u| (i64::from(u.numerator), i64::from(u.denominator))))
}

/// What a receiving scan found, before it is logged.
#[derive(Default)]
struct Outcome {
    refusal: Option<(&'static str, String)>,
    kind: &'static str,
    unit: Option<HandlingUnitId>,
    sku: Option<(SkuId, String)>,
    quantity: Option<i64>,
    order_line: Option<i16>,
    exception: Option<ReceivingExceptionId>,
}

impl Outcome {
    fn refuse(kind: &'static str, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            refusal: Some((code, message.into())),
            kind,
            ..Self::default()
        }
    }
}

impl ReceivingQaStore for PgDirectory {
    async fn line_products(
        &self,
        _organization: OrganizationId,
        receipt: GoodsReceiptId,
    ) -> AppResult<Vec<LineProduct>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows: Vec<(i16, Option<bool>, Option<bool>)> = sqlx::query_as(
            "SELECT r.line_no, p.cold, p.controlled FROM goods_receipt_lines r
             CROSS JOIN LATERAL receipt_line_product(r.goods_receipt_id, r.line_no) p
             WHERE r.goods_receipt_id = $1 ORDER BY r.line_no",
        )
        .bind(receipt.as_uuid())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        Ok(rows
            .into_iter()
            .map(|(line_no, cold, controlled)| LineProduct {
                line_no,
                cold_chain: cold.unwrap_or(false),
                controlled: controlled.unwrap_or(false),
            })
            .collect())
    }

    async fn receiving_flag(&self, _org: OrganizationId, branch: BranchId) -> AppResult<bool> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        flag_on(&mut conn, branch).await
    }

    async fn receive_scan(
        &self,
        meta: &CommandMeta,
        scan: &ReceiveScan,
    ) -> AppResult<ReceiveScanResult> {
        const SCOPE: &str = "procurement.goods_receipt.scan";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let key = meta
            .idempotency
            .as_ref()
            .ok_or_else(|| AppError::internal("a scan carries an idempotency key"))?
            .key
            .clone();
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let receipt = load_receipt(&mut tx, org, scan.receipt, true)
            .await?
            .ok_or(AppError::NotFound("goods receipt"))?;
        if receipt.status != ReceiptStatus::Draft {
            return Err(AppError::InvalidState(format!(
                "goods receipt {} is posted; scan deliveries into a draft",
                receipt.number
            )));
        }
        let order = load_order(&mut tx, org, receipt.purchase_order_id, false)
            .await?
            .ok_or_else(|| AppError::internal("a receipt's order vanished"))?;
        let site = scan_site(&mut tx, org, receipt.branch_id).await?;
        let code = classify(&scan.raw);
        let fields = pack_fields(&code, site.today.year());
        let expiry = fields.expiry.as_ref().map(|(_, d)| *d);
        let id = Uuid::now_v7();

        let outcome = match (&code, &fields.gtin, &fields.sscc) {
            // A pallet or case label: open it, or find it on this receipt.
            (ScannedCode::Gs1(_), None, Some(sscc)) => {
                let found: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
                    "SELECT id, goods_receipt_id FROM handling_units
                     WHERE organization_id = $1 AND sscc = $2",
                )
                .bind(org.as_uuid())
                .bind(sscc)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
                match found {
                    Some((unit, Some(r))) if r == receipt.id.as_uuid() => Outcome {
                        kind: "pallet",
                        unit: Some(HandlingUnitId::from_uuid(unit)),
                        ..Outcome::default()
                    },
                    Some(_) => Outcome::refuse(
                        "pallet",
                        "SSCC_KNOWN",
                        "this pallet label is already in Medina on another receipt",
                    ),
                    None => {
                        let unit = HandlingUnitId::new();
                        sqlx::query(
                            "INSERT INTO handling_units (id, organization_id, branch_id, sscc,
                                 kind, issuer, goods_receipt_id, created_by)
                             VALUES ($1, $2, $3, $4, $5, 'supplier', $6, $7)",
                        )
                        .bind(unit.as_uuid())
                        .bind(org.as_uuid())
                        .bind(receipt.branch_id.as_uuid())
                        .bind(sscc)
                        .bind(scan.unit_kind.unwrap_or(HandlingUnitKind::Pallet).as_str())
                        .bind(receipt.id.as_uuid())
                        .bind(user.as_uuid())
                        .execute(&mut *tx)
                        .await
                        .map_err(db)?;
                        Outcome {
                            kind: "pallet",
                            unit: Some(unit),
                            ..Outcome::default()
                        }
                    }
                }
            }
            (ScannedCode::Gs1(_) | ScannedCode::Gtin(_), Some(gtin), _) => {
                let count = scan.count.unwrap_or_else(|| match &code {
                    ScannedCode::Gs1(p) => p
                        .get("37")
                        .or_else(|| p.get("30"))
                        .and_then(|c| c.parse().ok())
                        .unwrap_or(1),
                    _ => 1,
                });
                self.receive_item(
                    &mut tx, meta, user, &receipt, &order, scan, gtin, &fields, expiry, count,
                    site.today,
                )
                .await?
            }
            _ => Outcome::refuse(
                "item",
                "NOT_A_PRODUCT_CODE",
                "scan the case's GS1 code (GTIN, lot and expiry) or the pallet's SSCC",
            ),
        };

        let accepted = outcome.refusal.is_none();
        sqlx::query(
            "INSERT INTO scan_events (id, organization_id, branch_id, user_id, device, raw, entry,
                 action, code_kind, result, refusal_code, refusal_message, gtin, lot,
                 expiry_printed, expires_on, serial, sscc, sku_id, unit_code, quantity,
                 event_offset, site_gln, business_step, disposition, idempotency_key,
                 goods_receipt_id, handling_unit_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 'receive', $8, $9, $10, $11, $12, $13, $14,
                     $15, $16, $17, $18, $19, $20, $21, $22, $23, $24, $25, $26, $27)",
        )
        .bind(id)
        .bind(org.as_uuid())
        .bind(receipt.branch_id.as_uuid())
        .bind(user.as_uuid())
        .bind(scan.device.as_deref())
        .bind(&scan.raw)
        .bind(scan.entry.as_str())
        .bind(match &code {
            ScannedCode::Gs1(_) => "gs1",
            ScannedCode::Gtin(_) => "gtin",
            ScannedCode::Other(_) => "unknown",
        })
        .bind(if accepted { "accepted" } else { "refused" })
        .bind(outcome.refusal.as_ref().map(|(c, _)| *c))
        .bind(outcome.refusal.as_ref().map(|(_, m)| m.as_str()))
        .bind(fields.gtin.as_deref())
        .bind(fields.lot.as_deref())
        .bind(fields.expiry.as_ref().map(|(p, _)| p.as_str()))
        .bind(expiry)
        .bind(fields.serial.as_deref())
        .bind(fields.sscc.as_deref())
        .bind(outcome.sku.as_ref().map(|(s, _)| s.as_uuid()))
        .bind(outcome.sku.as_ref().map(|(_, u)| u.as_str()))
        .bind(outcome.quantity.filter(|_| accepted))
        .bind(&site.offset)
        .bind(site.gln.as_deref())
        .bind(accepted.then_some("receiving"))
        .bind(accepted.then_some("non_sellable_other"))
        .bind(&key)
        .bind(receipt.id.as_uuid())
        .bind(outcome.unit.map(|u| u.as_uuid()))
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
                code: "SCAN_KEY_USED",
                message: "this idempotency key was already used for another scan".into(),
            },
            _ => db(e),
        })?;
        let after = load_receipt(&mut tx, org, receipt.id, false).await?;
        let result = ReceiveScanResult {
            scan_id: id,
            result: if accepted { "accepted" } else { "refused" }.into(),
            refusal_code: outcome.refusal.as_ref().map(|(c, _)| (*c).to_owned()),
            refusal_message: outcome.refusal.map(|(_, m)| m),
            kind: outcome.kind.into(),
            handling_unit_id: outcome.unit,
            sscc: fields.sscc.clone(),
            sku_id: outcome.sku.as_ref().map(|(s, _)| *s),
            gtin: fields.gtin.clone(),
            lot_number: fields.lot.clone(),
            expires_on: expiry,
            quantity: outcome.quantity.filter(|_| accepted),
            order_line_no: outcome.order_line,
            exception_id: outcome.exception,
            receipt: after,
        };
        complete(&mut tx, meta, SCOPE, &result).await?;
        tx.commit().await.map_err(db)?;
        Ok(result)
    }

    async fn handling_units(
        &self,
        organization: OrganizationId,
        receipt: GoodsReceiptId,
    ) -> AppResult<Vec<HandlingUnit>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_units(&mut conn, organization, receipt).await
    }

    async fn witness_receipt(
        &self,
        meta: &CommandMeta,
        receipt: GoodsReceiptId,
        expected_version: i32,
    ) -> AppResult<ReceiptWitness> {
        const SCOPE: &str = "procurement.goods_receipt.witness";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let r = load_receipt(&mut tx, org, receipt, true)
            .await?
            .ok_or(AppError::NotFound("goods receipt"))?;
        if r.status != ReceiptStatus::Draft {
            return Err(AppError::InvalidState(format!(
                "goods receipt {} is posted; the second count is of a draft",
                r.number
            )));
        }
        check_version(r.version, expected_version)?;
        if r.created_by == user {
            return Err(AppError::SelfApproval);
        }
        let row = sqlx::query(
            "INSERT INTO goods_receipt_witnesses (goods_receipt_id, organization_id,
                 receipt_version, witnessed_by)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (goods_receipt_id) DO UPDATE
                 SET receipt_version = EXCLUDED.receipt_version,
                     witnessed_by = EXCLUDED.witnessed_by, witnessed_at = now()
             RETURNING receipt_version, witnessed_by, witnessed_at",
        )
        .bind(receipt.as_uuid())
        .bind(org.as_uuid())
        .bind(r.version)
        .bind(user.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let witness = ReceiptWitness {
            goods_receipt_id: receipt,
            receipt_version: row.try_get("receipt_version").map_err(db)?,
            witnessed_by: UserId::from_uuid(row.try_get("witnessed_by").map_err(db)?),
            witnessed_at: row.try_get("witnessed_at").map_err(db)?,
        };
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.goods_receipt.witnessed",
                object_type: "goods_receipt",
                object_id: Some(receipt.as_uuid()),
                reason: None,
                changes: json!({ "number": r.number, "receipt_version": r.version }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &witness).await?;
        tx.commit().await.map_err(db)?;
        Ok(witness)
    }

    async fn get_witness(
        &self,
        organization: OrganizationId,
        receipt: GoodsReceiptId,
    ) -> AppResult<Option<ReceiptWitness>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        sqlx::query(
            "SELECT receipt_version, witnessed_by, witnessed_at FROM goods_receipt_witnesses
             WHERE organization_id = $1 AND goods_receipt_id = $2",
        )
        .bind(organization.as_uuid())
        .bind(receipt.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .map(|row| {
            Ok(ReceiptWitness {
                goods_receipt_id: receipt,
                receipt_version: row.try_get("receipt_version").map_err(db)?,
                witnessed_by: UserId::from_uuid(row.try_get("witnessed_by").map_err(db)?),
                witnessed_at: row.try_get("witnessed_at").map_err(db)?,
            })
        })
        .transpose()
    }

    async fn review(&self, meta: &CommandMeta, new: &NewQualityReview) -> AppResult<QualityReview> {
        const SCOPE: &str = "procurement.quality_review.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let receipt = load_receipt(&mut tx, org, new.receipt, true)
            .await?
            .ok_or(AppError::NotFound("goods receipt"))?;
        if receipt.status != ReceiptStatus::Posted {
            return Err(AppError::InvalidState(format!(
                "goods receipt {} is not posted; only posted stock is in quarantine",
                receipt.number
            )));
        }
        if receipt.created_by == user || receipt.posted_by == Some(user) {
            return Err(AppError::SelfApproval);
        }
        let line = receipt
            .lines
            .iter()
            .find(|l| l.line_no == new.line_no)
            .ok_or(AppError::NotFound("goods receipt line"))?;
        if new.outcome == QualityOutcome::Release {
            let (cold, _) = line_product(&mut tx, receipt.id, line.line_no).await?;
            release_allowed(&new.checklist, cold).map_err(|r| AppError::Precondition {
                code: r.code(),
                message: r.message().into(),
            })?;
        }
        let base = to_base(&mut tx, org, line.sku_id, &new.unit, new.quantity).await?;
        let there = match new.from_bucket {
            StockBucket::OnHold => line.on_hold_base_quantity,
            _ => line.in_quarantine_base_quantity,
        };
        if base > there {
            return Err(AppError::Precondition {
                code: "OVER_RELEASE",
                message: format!(
                    "receipt line {} has {there} base units {}; {base} is too many",
                    line.line_no,
                    if new.from_bucket == StockBucket::OnHold {
                        "on hold"
                    } else {
                        "in quarantine"
                    }
                ),
            });
        }
        let id = QualityReviewId::new();
        sqlx::query(
            "INSERT INTO quality_reviews (id, organization_id, branch_id, goods_receipt_id,
                 receipt_line_no, outcome, from_bucket, quantity, unit_code, base_quantity,
                 reason, damage_ok, paperwork_ok, supplier_licence_ok, recall_checked,
                 cold_logger, cold_reading, reviewed_by)
             VALUES ($1, $2, $3, $4, $5, $6::quality_outcome, $7::stock_bucket, $8, $9, $10,
                 $11, $12, $13, $14, $15, $16, $17, $18)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(receipt.branch_id.as_uuid())
        .bind(receipt.id.as_uuid())
        .bind(line.line_no)
        .bind(new.outcome.as_str())
        .bind(new.from_bucket.as_str())
        .bind(new.quantity)
        .bind(new.unit.as_str())
        .bind(base)
        .bind(new.reason.as_deref())
        .bind(new.checklist.damage_ok)
        .bind(new.checklist.paperwork_ok)
        .bind(new.checklist.supplier_licence_ok)
        .bind(new.checklist.recall_checked)
        .bind(new.checklist.cold_logger.map(|l| l.as_str()))
        .bind(new.cold_reading.as_deref())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(refused)?;
        let review = load_review(&mut tx, org, id)
            .await?
            .ok_or_else(|| AppError::internal("a review vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "inventory.quality.reviewed",
                object_type: "goods_receipt",
                object_id: Some(receipt.id.as_uuid()),
                reason: new.reason.as_deref(),
                changes: json!({
                    "review_id": id, "receipt_line_no": line.line_no,
                    "outcome": new.outcome.as_str(), "from_bucket": new.from_bucket.as_str(),
                    "quantity": new.quantity, "unit_code": new.unit.as_str(),
                    "base_quantity": base, "checklist": review.checklist,
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &review).await?;
        tx.commit().await.map_err(db)?;
        Ok(review)
    }

    async fn close_review(
        &self,
        meta: &CommandMeta,
        id: QualityReviewId,
        expected_version: i32,
        close: &ReviewClose,
    ) -> AppResult<QualityReview> {
        const SCOPE: &str = "procurement.quality_review.close";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        // The receipt first, as every decision on it does, then the review.
        let receipt_id: Uuid = sqlx::query_scalar(
            "SELECT goods_receipt_id FROM quality_reviews WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("quality review"))?;
        let receipt = load_receipt(&mut tx, org, GoodsReceiptId::from_uuid(receipt_id), true)
            .await?
            .ok_or_else(|| AppError::internal("a review's receipt vanished"))?;
        sqlx::query("SELECT 1 FROM quality_reviews WHERE id = $1 FOR UPDATE")
            .bind(id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let review = load_review(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("quality review"))?;
        check_version(review.version, expected_version)?;
        if review.status.as_str() != "pending" {
            return Err(AppError::InvalidState(format!(
                "the review is {}",
                review.status.as_str()
            )));
        }
        let (status, action, decision, note) = match close {
            ReviewClose::Confirm => {
                if review.reviewed_by == user
                    || receipt.created_by == user
                    || receipt.posted_by == Some(user)
                {
                    return Err(AppError::SelfApproval);
                }
                let unit =
                    UnitCode::parse("unit_code", &review.unit_code).map_err(AppError::internal)?;
                let decision = decide_in(
                    &mut tx,
                    meta,
                    user,
                    &receipt,
                    &NewQualityDecision {
                        receipt: receipt.id,
                        line_no: review.receipt_line_no,
                        outcome: review.outcome,
                        from_bucket: review.from_bucket,
                        bucket: match review.outcome {
                            QualityOutcome::Reject => StockBucket::Rejected,
                            _ => StockBucket::Available,
                        },
                        quantity: review.quantity,
                        unit,
                        reason: review.reason.clone(),
                    },
                    Some(id),
                )
                .await?;
                (
                    "confirmed",
                    "inventory.quality.confirmed",
                    Some(decision.id),
                    None,
                )
            }
            ReviewClose::Refuse(note) => {
                if review.reviewed_by == user {
                    return Err(AppError::SelfApproval);
                }
                (
                    "refused",
                    "inventory.quality.refused",
                    None,
                    Some(note.as_str()),
                )
            }
            ReviewClose::Withdraw => {
                if review.reviewed_by != user {
                    return Err(AppError::Forbidden(
                        "only the person who signed a review withdraws it".into(),
                    ));
                }
                ("withdrawn", "inventory.quality.withdrawn", None, None)
            }
        };
        sqlx::query(
            "UPDATE quality_reviews SET status = $2, closed_by = $3, closed_at = now(),
                 close_note = $4, decision_id = $5, version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(status)
        .bind(user.as_uuid())
        .bind(note)
        .bind(decision.map(|d| d.as_uuid()))
        .execute(&mut *tx)
        .await
        .map_err(refused)?;
        let after = load_review(&mut tx, org, id)
            .await?
            .ok_or_else(|| AppError::internal("a review vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action,
                object_type: "goods_receipt",
                object_id: Some(receipt.id.as_uuid()),
                reason: note,
                changes: json!({
                    "review_id": id, "receipt_line_no": review.receipt_line_no,
                    "decision_id": decision, "status": status,
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        commit_ledger(tx).await?;
        Ok(after)
    }

    async fn get_review(
        &self,
        organization: OrganizationId,
        id: QualityReviewId,
    ) -> AppResult<Option<QualityReview>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_review(&mut conn, organization, id).await
    }

    async fn reviews(
        &self,
        organization: OrganizationId,
        filter: &ReviewFilter,
    ) -> AppResult<Vec<QualityReview>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let branches: Option<Vec<Uuid>> = filter
            .branches
            .as_ref()
            .map(|b| b.iter().map(|x| x.as_uuid()).collect());
        sqlx::query(AssertSqlSafe(format!(
            "{REVIEW_SELECT}
               AND ($2::uuid IS NULL OR v.goods_receipt_id = $2)
               AND ($3::uuid[] IS NULL OR v.branch_id = ANY($3))
               AND ($4::text IS NULL OR v.status = $4)
             ORDER BY v.reviewed_at DESC, v.id DESC LIMIT 500"
        )))
        .bind(organization.as_uuid())
        .bind(filter.receipt.map(|r| r.as_uuid()))
        .bind(branches)
        .bind(filter.status.map(|s| s.as_str()))
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        .map(review_row)
        .collect()
    }

    async fn queue(
        &self,
        organization: OrganizationId,
        branches: Option<&[BranchId]>,
    ) -> AppResult<Vec<QueueLine>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let branches: Option<Vec<Uuid>> = branches.map(|b| b.iter().map(|x| x.as_uuid()).collect());
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT * FROM (
                 SELECT g.id AS goods_receipt_id, g.number, g.purchase_order_id, g.branch_id,
                        g.location_id, g.received_on, g.created_by, g.posted_by, r.line_no,
                        o.sku_id, o.unit_code, r.lot_number, r.expires_on,
                        p.cold, h.is_controlled,
                        (SELECT COALESCE(x.resolution, x.status) FROM receiving_exceptions x
                         WHERE x.goods_receipt_id = g.id AND x.receipt_line_no = r.line_no
                           AND x.kind = 'short_expiry') AS short_expiry,
                        {LINE_QUALITY}
                 FROM goods_receipts g
                 JOIN goods_receipt_lines r ON r.goods_receipt_id = g.id
                 JOIN purchase_order_lines o
                   ON o.purchase_order_id = r.purchase_order_id AND o.line_no = r.order_line_no
                 JOIN skus s ON s.id = o.sku_id
                 LEFT JOIN product_handling h
                   ON h.organization_id = s.organization_id AND h.product_id = s.product_id
                 CROSS JOIN LATERAL receipt_line_product(g.id, r.line_no) p
                 WHERE g.organization_id = $1 AND g.status = 'posted'
                   AND ($2::uuid[] IS NULL OR g.branch_id = ANY($2))
             ) q
             WHERE q.in_quarantine_base_quantity > 0 OR q.on_hold_base_quantity > 0
             ORDER BY q.number, q.line_no
             LIMIT 1000"
        )))
        .bind(organization.as_uuid())
        .bind(&branches)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let receipts: Vec<Uuid> = rows
            .iter()
            .map(|r| r.try_get("goods_receipt_id").map_err(db))
            .collect::<AppResult<_>>()?;
        let mut pending: BTreeMap<(Uuid, i16), Vec<QualityReview>> = BTreeMap::new();
        for r in sqlx::query(AssertSqlSafe(format!(
            "{REVIEW_SELECT} AND v.status = 'pending' AND v.goods_receipt_id = ANY($2)
             ORDER BY v.reviewed_at"
        )))
        .bind(organization.as_uuid())
        .bind(&receipts)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        {
            let review = review_row(r)?;
            pending
                .entry((review.goods_receipt_id.as_uuid(), review.receipt_line_no))
                .or_default()
                .push(review);
        }
        rows.iter()
            .map(|r| {
                let receipt: Uuid = r.try_get("goods_receipt_id").map_err(db)?;
                let line: i16 = r.try_get("line_no").map_err(db)?;
                let posted_by: Option<Uuid> = r.try_get("posted_by").map_err(db)?;
                Ok(QueueLine {
                    goods_receipt_id: GoodsReceiptId::from_uuid(receipt),
                    receipt_number: r.try_get("number").map_err(db)?,
                    purchase_order_id: PurchaseOrderId::from_uuid(
                        r.try_get("purchase_order_id").map_err(db)?,
                    ),
                    branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
                    location_id: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
                    received_on: r.try_get("received_on").map_err(db)?,
                    line_no: line,
                    sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
                    unit_code: r.try_get("unit_code").map_err(db)?,
                    lot_number: r.try_get("lot_number").map_err(db)?,
                    expires_on: r.try_get("expires_on").map_err(db)?,
                    received_base_quantity: r.try_get("received_base_quantity").map_err(db)?,
                    in_quarantine_base_quantity: r
                        .try_get("in_quarantine_base_quantity")
                        .map_err(db)?,
                    on_hold_base_quantity: r.try_get("on_hold_base_quantity").map_err(db)?,
                    cold_chain: r
                        .try_get::<Option<bool>, _>("cold")
                        .map_err(db)?
                        .unwrap_or(false),
                    controlled: r.try_get("is_controlled").map_err(db)?,
                    short_expiry: r.try_get("short_expiry").map_err(db)?,
                    created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
                    posted_by: posted_by.map(UserId::from_uuid),
                    pending: pending.remove(&(receipt, line)).unwrap_or_default(),
                })
            })
            .collect()
    }

    async fn report_exception(
        &self,
        meta: &CommandMeta,
        new: &NewReceivingException,
    ) -> AppResult<ReceivingException> {
        const SCOPE: &str = "procurement.receiving_exception.report";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let receipt = load_receipt(&mut tx, org, new.receipt, false)
            .await?
            .ok_or(AppError::NotFound("goods receipt"))?;
        let line = match new.line_no {
            Some(no) => Some(
                receipt
                    .lines
                    .iter()
                    .find(|l| l.line_no == no)
                    .ok_or(AppError::NotFound("goods receipt line"))?,
            ),
            None => None,
        };
        let id = raise(
            &mut tx,
            meta,
            user,
            &Raised {
                branch: receipt.branch_id,
                order: receipt.purchase_order_id,
                receipt: Some(receipt.id),
                line_no: new.line_no,
                kind: new.kind,
                raw: None,
                gtin: None,
                sku: line.map(|l| l.sku_id),
                lot: line.map(|l| l.lot_number.as_str()),
                expires_on: line.map(|l| l.expires_on),
                quantity: new.quantity,
                unit_code: line.map(|l| l.unit_code.as_str()),
                note: new.note.as_deref(),
                photo_ref: new.photo_ref.as_deref(),
                location: new.location,
            },
        )
        .await?;
        let found = load_exception(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("an exception vanished"))?;
        complete(&mut tx, meta, SCOPE, &found).await?;
        tx.commit().await.map_err(db)?;
        Ok(found)
    }

    async fn resolve_exception(
        &self,
        meta: &CommandMeta,
        id: ReceivingExceptionId,
        expected_version: i32,
        resolution: ExceptionResolution,
        note: Option<String>,
    ) -> AppResult<ReceivingException> {
        const SCOPE: &str = "procurement.receiving_exception.resolve";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let found = load_exception(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("receiving exception"))?;
        check_version(found.version, expected_version)?;
        if found.status != "open" {
            return Err(AppError::InvalidState(
                "the receiving exception is already resolved".into(),
            ));
        }
        sqlx::query(
            "UPDATE receiving_exceptions SET status = 'resolved', resolution = $2,
                 resolution_note = $3, resolved_by = $4, resolved_at = now(),
                 version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(resolution.as_str())
        .bind(note.as_deref())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.receiving_exception.resolved",
                object_type: "receiving_exception",
                object_id: Some(id.as_uuid()),
                reason: note.as_deref(),
                changes: json!({
                    "kind": found.kind.as_str(), "resolution": resolution.as_str(),
                    "goods_receipt_id": found.goods_receipt_id,
                }),
            },
        )
        .await?;
        let after = load_exception(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("an exception vanished"))?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn get_exception(
        &self,
        organization: OrganizationId,
        id: ReceivingExceptionId,
    ) -> AppResult<Option<ReceivingException>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_exception(&mut conn, organization, id, false).await
    }

    async fn exceptions(
        &self,
        organization: OrganizationId,
        filter: &ExceptionFilter,
    ) -> AppResult<Vec<ReceivingException>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let branches: Option<Vec<Uuid>> = filter
            .branches
            .as_ref()
            .map(|b| b.iter().map(|x| x.as_uuid()).collect());
        sqlx::query(AssertSqlSafe(format!(
            "SELECT {EXCEPTION_COLUMNS} FROM receiving_exceptions
             WHERE organization_id = $1
               AND ($2::uuid[] IS NULL OR branch_id = ANY($2))
               AND ($3::uuid IS NULL OR goods_receipt_id = $3)
               AND ($4::boolean IS NULL OR (status = 'open') = $4)
             ORDER BY created_at DESC, id DESC LIMIT 500"
        )))
        .bind(organization.as_uuid())
        .bind(branches)
        .bind(filter.receipt.map(|r| r.as_uuid()))
        .bind(filter.open)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        .map(exception_row)
        .collect()
    }
}

impl PgDirectory {
    /// A case or pack scanned against a draft: its order line, its quantity in the order's
    /// unit, the line of its lot, and the open pallet it goes onto. Refusals that buying has
    /// to decide are reported as exceptions.
    #[allow(clippy::too_many_arguments)]
    async fn receive_item(
        &self,
        tx: &mut PgConnection,
        meta: &CommandMeta,
        user: UserId,
        receipt: &GoodsReceipt,
        order: &medina_application::ports::procurement::PurchaseOrder,
        scan: &ReceiveScan,
        gtin: &str,
        fields: &medina_domain::scanning::PackFields,
        expiry: Option<Date>,
        count: i64,
        today: Date,
    ) -> AppResult<Outcome> {
        let org = meta.organization_id;
        let raised = |kind: ExceptionKind, sku: Option<SkuId>, note: &'static str| Raised {
            branch: receipt.branch_id,
            order: receipt.purchase_order_id,
            receipt: Some(receipt.id),
            line_no: None,
            kind,
            raw: Some(scan.raw.as_str()),
            gtin: Some(gtin),
            sku,
            lot: fields.lot.as_deref(),
            expires_on: expiry,
            quantity: Some(count),
            unit_code: None,
            note: Some(note),
            photo_ref: None,
            location: None,
        };
        let Some((sku, scanned_unit)) = barcode_sku(tx, org, gtin).await? else {
            let x = raise(
                tx,
                meta,
                user,
                &raised(
                    ExceptionKind::UnknownItem,
                    None,
                    "unknown product: put it in UNEX, on hold, for buying",
                ),
            )
            .await?;
            return Ok(Outcome {
                exception: Some(x),
                ..Outcome::refuse(
                    "item",
                    "UNKNOWN_PRODUCT",
                    "Medina does not know this product: put it in unexpected goods (UNEX) for buying",
                )
            });
        };
        let (Some(lot), Some(expires_on)) = (fields.lot.as_deref(), expiry) else {
            return Ok(Outcome {
                sku: Some((sku, scanned_unit)),
                ..Outcome::refuse(
                    "item",
                    "LOT_AND_EXPIRY_NEEDED",
                    "scan the case's GS1 code with its lot and expiry, or enter the line by hand",
                )
            });
        };
        if expires_on <= today {
            return Ok(Outcome {
                sku: Some((sku, scanned_unit)),
                ..Outcome::refuse(
                    "item",
                    "EXPIRED",
                    format!("expired on {expires_on}: refuse it"),
                )
            });
        }
        // The order's lines for the product, the first with something still to come.
        let on_order: Vec<_> = order.lines.iter().filter(|l| l.sku_id == sku).collect();
        if on_order.is_empty() {
            let x = raise(
                tx,
                meta,
                user,
                &raised(
                    ExceptionKind::NotOnOrder,
                    Some(sku),
                    "not on this order: put it in UNEX, on hold, for buying",
                ),
            )
            .await?;
            return Ok(Outcome {
                sku: Some((sku, scanned_unit)),
                exception: Some(x),
                ..Outcome::refuse(
                    "item",
                    "NOT_ON_ORDER",
                    format!(
                        "order {} does not have this product: put it in UNEX for buying",
                        order.number
                    ),
                )
            });
        }
        let scanned = unit_ratio(tx, org, sku, &scanned_unit)
            .await?
            .ok_or_else(|| AppError::internal("a barcode's unit is not approved"))?;
        let on_draft = |line_no: i16| {
            receipt
                .lines
                .iter()
                .filter(|l| l.order_line_no == line_no)
                .map(|l| l.quantity)
                .sum::<i64>()
        };
        let mut chosen = None;
        for ol in &on_order {
            let quantity = match scanned_quantity(
                count,
                scanned,
                (i64::from(ol.numerator), i64::from(ol.denominator)),
            ) {
                Ok(q) => q,
                Err(message) => {
                    return Ok(Outcome {
                        sku: Some((sku, scanned_unit)),
                        ..Outcome::refuse("item", "UNIT_NOT_WHOLE", message)
                    });
                }
            };
            let left = ol.quantity - ol.received_quantity - on_draft(ol.line_no);
            if quantity <= left {
                chosen = Some((*ol, quantity));
                break;
            }
            if chosen.is_none() {
                chosen = Some((*ol, quantity));
            }
        }
        let (ol, quantity) = chosen.ok_or_else(|| AppError::internal("no order line"))?;
        let left = ol.quantity - ol.received_quantity - on_draft(ol.line_no);
        if quantity > left {
            let x = raise(
                tx,
                meta,
                user,
                &Raised {
                    unit_code: Some(ol.unit_code.as_str()),
                    quantity: Some(quantity),
                    ..raised(
                        ExceptionKind::OverDelivery,
                        Some(sku),
                        "more than the order waits for: put the extra in UNEX for buying",
                    )
                },
            )
            .await?;
            return Ok(Outcome {
                sku: Some((sku, scanned_unit)),
                order_line: Some(ol.line_no),
                exception: Some(x),
                ..Outcome::refuse(
                    "item",
                    "OVER_DELIVERY",
                    format!(
                        "order line {} waits for {left} {}; this scan is {quantity}: put the extra in UNEX for buying",
                        ol.line_no, ol.unit_code
                    ),
                )
            });
        }
        // The draft line of this order line and lot, or a new one.
        let existing: Option<(i16, Date)> = sqlx::query_as(
            "SELECT line_no, expires_on FROM goods_receipt_lines
             WHERE goods_receipt_id = $1 AND order_line_no = $2
               AND batch_lot_key(lot_number) = batch_lot_key($3)",
        )
        .bind(receipt.id.as_uuid())
        .bind(ol.line_no)
        .bind(lot)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let precision = match &fields.expiry {
            Some((printed, _)) if printed.ends_with("00") => "month",
            _ => "day",
        };
        match existing {
            Some((_, on_line)) if on_line != expires_on => {
                return Ok(Outcome {
                    sku: Some((sku, scanned_unit)),
                    ..Outcome::refuse(
                        "item",
                        "LOT_EXPIRY_MISMATCH",
                        format!(
                            "lot {lot} is on the receipt with expiry {on_line}, not {expires_on}"
                        ),
                    )
                });
            }
            Some((line_no, _)) => {
                sqlx::query(
                    "UPDATE goods_receipt_lines SET quantity = quantity + $3
                     WHERE goods_receipt_id = $1 AND line_no = $2",
                )
                .bind(receipt.id.as_uuid())
                .bind(line_no)
                .bind(quantity)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
            None => {
                sqlx::query(
                    "INSERT INTO goods_receipt_lines
                        (goods_receipt_id, line_no, organization_id, purchase_order_id,
                         order_line_no, quantity, bonus_quantity, lot_number, expires_on,
                         expiry_precision)
                     VALUES ($1, (SELECT COALESCE(max(line_no), 0) + 1 FROM goods_receipt_lines
                                  WHERE goods_receipt_id = $1),
                             $2, $3, $4, $5, 0, $6, $7, $8::expiry_precision)",
                )
                .bind(receipt.id.as_uuid())
                .bind(org.as_uuid())
                .bind(receipt.purchase_order_id.as_uuid())
                .bind(ol.line_no)
                .bind(quantity)
                .bind(lot)
                .bind(expires_on)
                .bind(precision)
                .execute(&mut *tx)
                .await
                .map_err(|e| match constraint(&e) {
                    Some((_, name)) if name == "goods_receipt_lines_line_no_check" => {
                        AppError::Precondition {
                            code: "TOO_MANY_LINES",
                            message: "a receipt has at most 200 lines".into(),
                        }
                    }
                    _ => db(e),
                })?;
            }
        }
        sqlx::query(
            "UPDATE goods_receipts SET version = version + 1, updated_by = $2, updated_at = now()
             WHERE id = $1",
        )
        .bind(receipt.id.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        // Onto the open pallet, as its own line per lot.
        if let Some(unit) = scan.handling_unit {
            let ok: Option<String> = sqlx::query_scalar(
                "SELECT status FROM handling_units
                 WHERE organization_id = $1 AND id = $2 AND goods_receipt_id = $3 FOR UPDATE",
            )
            .bind(org.as_uuid())
            .bind(unit.as_uuid())
            .bind(receipt.id.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            if ok.as_deref() != Some("receiving") {
                return Err(AppError::field(
                    "handling_unit_id",
                    "is not an open pallet of this receipt",
                ));
            }
            let serials: Vec<String> = fields.serial.iter().cloned().collect();
            sqlx::query(
                "INSERT INTO handling_unit_contents (handling_unit_id, line_no, organization_id,
                     purchase_order_id, order_line_no, lot_number, expires_on, quantity, serials)
                 VALUES ($1, (SELECT COALESCE(max(line_no), 0) + 1 FROM handling_unit_contents
                              WHERE handling_unit_id = $1),
                         $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (handling_unit_id, order_line_no, batch_lot_key(lot_number))
                 DO UPDATE SET quantity = handling_unit_contents.quantity + EXCLUDED.quantity,
                               serials = handling_unit_contents.serials || EXCLUDED.serials",
            )
            .bind(unit.as_uuid())
            .bind(org.as_uuid())
            .bind(receipt.purchase_order_id.as_uuid())
            .bind(ol.line_no)
            .bind(lot)
            .bind(expires_on)
            .bind(quantity)
            .bind(&serials)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        Ok(Outcome {
            refusal: None,
            kind: "item",
            unit: scan.handling_unit,
            sku: Some((sku, scanned_unit)),
            quantity: Some(quantity),
            order_line: Some(ol.line_no),
            exception: None,
        })
    }
}
