//! Stock ledger store (increment 3, ADR 0012): the one posting service.
//!
//! Each command is one transaction: claim the idempotency key, lock the source document,
//! read and check locations, SKUs, units and batches, post, lock the balances it takes from in
//! key order and check them, write the entries (the database updates the balances), audit,
//! and store the result. The migration re-checks every rule.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use medina_application::context::CommandMeta;
use medina_application::inventory::{
    LineFactor, REVERSAL_SOURCE, already_reversed, batch_expired, batch_mismatch,
    insufficient_stock, line_factor, line_field, signed_base, source_already_posted,
    unverified_sku,
};
use medina_application::ports::catalogue::ApprovedUnit;
use medina_application::ports::inventory::{
    BalanceFilter, BalanceKey, Batch, BatchRef, InventoryStore, LedgerDifference, NewPosting,
    POSTING_SKUS_SHOWN, PostedLine, Posting, PostingDocument, PostingFilter, PostingSku,
    PostingSource, PostingSummary, SkuStock, StockBalance,
};
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::naming::StockCode;
use medina_domain::inventory::{
    ExpiryPrecision, PostingKind, StockBucket, check_bin_move, check_lines, needs_quality_decision,
    status_change_allowed, status_changes,
};
use medina_domain::shared::ids::{
    BatchId, BranchId, GoodsReceiptId, LocationId, OrganizationId, PostingId, SkuId, SkuUomId,
    UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::catalogue::approved_uom;
use super::reservations::{balance_reserved, lock_stock, stock_reserved};
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, constraint, db};

const POST_SCOPE: &str = "inventory.post";
const REVERSE_SCOPE: &str = "inventory.reverse";

/// One line after reading the database: everything an entry needs.
#[derive(Debug, Clone)]
struct Resolved {
    index: usize,
    location: LocationId,
    sku: SkuId,
    /// `None` only when checking a retry against a lot that was never recorded.
    batch: Option<BatchId>,
    bucket: StockBucket,
    quantity: i64,
    entered_quantity: i64,
    entered_unit: String,
    factor: LineFactor,
}

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse()
        .map_err(|e| AppError::internal(format!("stored ledger data is invalid: {e}")))
}

/// Errors the database raises for ledger rules, as callers should see them.
fn ledger_error(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, name)) if name == "stock_balances_not_negative" => AppError::Precondition {
            code: "INSUFFICIENT_STOCK",
            message: "not enough stock for this posting".into(),
        },
        Some((_, name)) if name == "stock_reserved" => stock_reserved(None),
        Some((_, name)) if name == "stock_frozen" => super::counts::frozen(
            &e.as_database_error()
                .map(|d| d.message().to_owned())
                .unwrap_or_default(),
        ),
        Some((_, name)) if name == "inventory_postings_storage" => AppError::Precondition {
            code: "STORAGE_RULE",
            message: e
                .as_database_error()
                .map(|d| d.message().to_owned())
                .unwrap_or_default(),
        },
        _ => db(e),
    }
}

/// Serializes commands on one source document (organization, kind, id).
async fn lock_source(
    conn: &mut PgConnection,
    org: OrganizationId,
    kind: &str,
    id: Uuid,
) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("inventory_source:{org}:{kind}:{id}"))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    Ok(())
}

fn batch_row(row: &PgRow) -> AppResult<Batch> {
    let precision: String = row.try_get("expiry_precision").map_err(db)?;
    Ok(Batch {
        id: BatchId::from_uuid(row.try_get("batch_id").map_err(db)?),
        sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
        lot_number: row.try_get("lot_number").map_err(db)?,
        expires_on: row.try_get("expires_on").map_err(db)?,
        expiry_precision: stored::<ExpiryPrecision>(&precision)?,
        manufactured_on: row.try_get("manufactured_on").map_err(db)?,
    })
}

const BATCH_COLUMNS: &str = "b.id AS batch_id, b.sku_id, b.lot_number, b.expires_on, \
     b.expiry_precision::text AS expiry_precision, b.manufactured_on";

/// A posting with its lines, as stored.
async fn load_posting(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PostingId,
) -> AppResult<Option<Posting>> {
    let Some(row) = sqlx::query(
        "SELECT p.id, p.branch_id, p.site_seq, p.kind::text AS kind, p.source_type, p.source_id,
                p.reason, p.reverses_posting_id, p.posted_by, p.posted_at,
                (SELECT r.id FROM inventory_postings r WHERE r.reverses_posting_id = p.id)
                    AS reversed_by,
                sc.id AS count_id, sc.reference AS count_reference
         FROM inventory_postings p
         LEFT JOIN stock_count_postings scp ON scp.posting_id = p.id
         LEFT JOIN stock_counts sc ON sc.id = scp.count_id
         WHERE p.organization_id = $1 AND p.id = $2",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let lines = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT e.line_no, e.location_id, e.bucket::text AS bucket, e.quantity,
                e.entered_quantity, e.entered_unit, e.sku_uom_id, e.factor_numerator,
                e.factor_denominator, {BATCH_COLUMNS}
         FROM inventory_entries e JOIN batches b ON b.id = e.batch_id
         WHERE e.posting_id = $1 ORDER BY e.line_no"
    )))
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        let bucket: String = r.try_get("bucket").map_err(db)?;
        let batch = batch_row(r)?;
        Ok(PostedLine {
            line_no: r.try_get("line_no").map_err(db)?,
            location_id: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
            sku_id: batch.sku_id,
            batch,
            bucket: stored(&bucket)?,
            quantity: r.try_get("quantity").map_err(db)?,
            entered_quantity: r.try_get("entered_quantity").map_err(db)?,
            entered_unit: r.try_get("entered_unit").map_err(db)?,
            sku_uom_id: r
                .try_get::<Option<Uuid>, _>("sku_uom_id")
                .map_err(db)?
                .map(SkuUomId::from_uuid),
            factor_numerator: r.try_get("factor_numerator").map_err(db)?,
            factor_denominator: r.try_get("factor_denominator").map_err(db)?,
        })
    })
    .collect::<AppResult<Vec<_>>>()?;
    let kind: String = row.try_get("kind").map_err(db)?;
    Ok(Some(Posting {
        id,
        site: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
        site_seq: row.try_get("site_seq").map_err(db)?,
        kind: stored(&kind)?,
        source: PostingSource {
            kind: row.try_get("source_type").map_err(db)?,
            id: row.try_get("source_id").map_err(db)?,
        },
        reason: row.try_get("reason").map_err(db)?,
        reverses: row
            .try_get::<Option<Uuid>, _>("reverses_posting_id")
            .map_err(db)?
            .map(PostingId::from_uuid),
        reversed_by: row
            .try_get::<Option<Uuid>, _>("reversed_by")
            .map_err(db)?
            .map(PostingId::from_uuid),
        posted_by: UserId::from_uuid(row.try_get("posted_by").map_err(db)?),
        posted_at: row.try_get("posted_at").map_err(db)?,
        lines,
        document: document(&row)?,
    }))
}

/// The stock count a posting is a part of, if any.
fn document(row: &PgRow) -> AppResult<Option<PostingDocument>> {
    let id: Option<Uuid> = row.try_get("count_id").map_err(db)?;
    let reference: Option<String> = row.try_get("count_reference").map_err(db)?;
    Ok(id.zip(reference).map(|(id, reference)| PostingDocument {
        kind: medina_application::counts::COUNT_SOURCE.into(),
        id,
        reference,
    }))
}

fn summary_row(row: &PgRow) -> AppResult<PostingSummary> {
    let kind: String = row.try_get("kind").map_err(db)?;
    let id = |column: &str| -> AppResult<Option<PostingId>> {
        Ok(row
            .try_get::<Option<Uuid>, _>(column)
            .map_err(db)?
            .map(PostingId::from_uuid))
    };
    Ok(PostingSummary {
        id: PostingId::from_uuid(row.try_get("id").map_err(db)?),
        site: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
        site_seq: row.try_get("site_seq").map_err(db)?,
        kind: stored(&kind)?,
        source: PostingSource {
            kind: row.try_get("source_type").map_err(db)?,
            id: row.try_get("source_id").map_err(db)?,
        },
        reason: row.try_get("reason").map_err(db)?,
        reverses: id("reverses_posting_id")?,
        reversed_by: id("reversed_by")?,
        posted_by: UserId::from_uuid(row.try_get("posted_by").map_err(db)?),
        posted_by_name: row.try_get("display_name").map_err(db)?,
        posted_at: row.try_get("posted_at").map_err(db)?,
        line_count: row.try_get("line_count").map_err(db)?,
        sku_count: row.try_get("sku_count").map_err(db)?,
        skus: posting_skus(row)?,
        document: document(row)?,
    })
}

fn posting_skus(row: &PgRow) -> AppResult<Vec<PostingSku>> {
    let ids: Vec<Uuid> = row.try_get("sku_ids").map_err(db)?;
    let codes: Vec<i64> = row.try_get("sku_codes").map_err(db)?;
    let labels: Vec<String> = row.try_get("sku_labels").map_err(db)?;
    ids.into_iter()
        .zip(codes)
        .zip(labels)
        .map(|((id, code), label)| {
            let code = u64::try_from(code)
                .map_err(AppError::internal)
                .and_then(|n| StockCode::from_sequence(n).map_err(AppError::internal))?;
            Ok(PostingSku {
                id: SkuId::from_uuid(id),
                stock_code: code,
                label,
            })
        })
        .collect()
}

fn balance_row(row: &PgRow) -> AppResult<StockBalance> {
    let bucket: String = row.try_get("bucket").map_err(db)?;
    let batch = batch_row(row)?;
    Ok(StockBalance {
        location_id: LocationId::from_uuid(row.try_get("location_id").map_err(db)?),
        location_code: row.try_get("location_code").map_err(db)?,
        sku_id: batch.sku_id,
        batch,
        bucket: stored(&bucket)?,
        quantity: row.try_get("quantity").map_err(db)?,
        expired: row.try_get("expired").map_err(db)?,
        reserved: row.try_get("reserved").map_err(db)?,
        last_posting_id: PostingId::from_uuid(row.try_get("last_posting_id").map_err(db)?),
        updated_at: row.try_get("updated_at").map_err(db)?,
    })
}

/// The site must be an active branch of the organization.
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

/// Reads and checks every line: its location is an active, non-transit location of the site;
/// its SKU is in the organization (and approved when stock is added); its unit converts
/// exactly; its batch is the SKU's, recorded now for a new lot when `record` (else left
/// `None`). Lines come back in request order.
async fn resolve(
    conn: &mut PgConnection,
    org: OrganizationId,
    posting: &NewPosting,
    actor: UserId,
    record: bool,
) -> AppResult<Vec<Resolved>> {
    let location_ids: Vec<Uuid> = posting
        .lines
        .iter()
        .map(|l| l.location_id.as_uuid())
        .collect();
    let locations: HashMap<Uuid, (Uuid, String, bool)> = sqlx::query(
        // FOR SHARE: a location cannot be retired while a posting into it is under way
        // (retiring takes FOR UPDATE and then checks the location is empty).
        "SELECT id, branch_id, location_type::text AS location_type, active
         FROM locations WHERE organization_id = $1 AND id = ANY($2) FOR SHARE",
    )
    .bind(org.as_uuid())
    .bind(&location_ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok((
            r.try_get("id").map_err(db)?,
            (
                r.try_get("branch_id").map_err(db)?,
                r.try_get("location_type").map_err(db)?,
                r.try_get("active").map_err(db)?,
            ),
        ))
    })
    .collect::<AppResult<_>>()?;
    let sku_ids: Vec<Uuid> = posting.lines.iter().map(|l| l.sku_id.as_uuid()).collect();
    let skus: HashMap<Uuid, (String, String)> = sqlx::query(
        "SELECT id, status::text AS status, base_unit FROM skus
         WHERE organization_id = $1 AND id = ANY($2)",
    )
    .bind(org.as_uuid())
    .bind(&sku_ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok((
            r.try_get("id").map_err(db)?,
            (
                r.try_get("status").map_err(db)?,
                r.try_get("base_unit").map_err(db)?,
            ),
        ))
    })
    .collect::<AppResult<_>>()?;

    let mut units: HashMap<(SkuId, String), Option<ApprovedUnit>> = HashMap::new();
    let mut out = Vec::with_capacity(posting.lines.len());
    for (i, line) in posting.lines.iter().enumerate() {
        match locations.get(&line.location_id.as_uuid()) {
            None => return Err(line_field(i, "location_id", "no such location")),
            Some((branch, _, _)) if *branch != posting.site.as_uuid() => {
                return Err(line_field(
                    i,
                    "location_id",
                    "not a location of the posting's site",
                ));
            }
            Some((_, _, false)) => {
                return Err(line_field(i, "location_id", "the location is inactive"));
            }
            Some((_, kind, _))
                if kind == "transit"
                    && !matches!(
                        posting.kind,
                        PostingKind::TransferDispatch
                            | PostingKind::TransitRelease
                            | PostingKind::SalesDispatch
                            | PostingKind::SalesDelivery
                            | PostingKind::DeliveryReturn
                    ) =>
            {
                return Err(line_field(
                    i,
                    "location_id",
                    "stock enters transit only through a transfer or a delivery run",
                ));
            }
            Some((_, kind, _))
                if kind == "dispatch"
                    && !matches!(
                        posting.kind,
                        PostingKind::SalesPick
                            | PostingKind::SalesDispatch
                            | PostingKind::DeliveryReturn
                            | PostingKind::PickReturn
                    ) =>
            {
                return Err(line_field(
                    i,
                    "location_id",
                    "staged stock moves only by picking, dispatch and returns",
                ));
            }
            Some(_) => {}
        }
        let Some((status, base_unit)) = skus.get(&line.sku_id.as_uuid()) else {
            return Err(line_field(i, "sku_id", "no such SKU"));
        };
        if line.quantity > 0 && status != "approved" {
            return Err(unverified_sku(i));
        }
        let unit_key = (line.sku_id, line.unit.as_str().to_owned());
        if !units.contains_key(&unit_key) {
            let uom = approved_uom(conn, org, line.sku_id, line.unit.as_str()).await?;
            let approved = uom.map(|uom| ApprovedUnit {
                base_unit: base_unit.clone(),
                uom,
            });
            units.insert(unit_key.clone(), approved);
        }
        let entered = line.quantity.unsigned_abs();
        let factor = line_factor(
            i,
            posting.kind,
            base_unit,
            line.unit.as_str(),
            units[&unit_key].as_ref(),
            entered,
        )?;
        let quantity = signed_base(i, line.quantity, factor.base_quantity)?;
        let batch = match &line.batch {
            BatchRef::Id(id) => {
                let sku: Option<Uuid> = sqlx::query_scalar(
                    "SELECT sku_id FROM batches WHERE organization_id = $1 AND id = $2",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .fetch_optional(&mut *conn)
                .await
                .map_err(db)?;
                match sku {
                    Some(sku) if sku == line.sku_id.as_uuid() => Some(*id),
                    Some(_) => return Err(line_field(i, "batch_id", "not a batch of this SKU")),
                    None => return Err(line_field(i, "batch_id", "no such batch")),
                }
            }
            BatchRef::Lot {
                lot_number,
                expiry,
                manufactured_on,
            } => lot_batch(
                conn,
                org,
                line.sku_id,
                (lot_number.as_str(), expiry.expires_on, expiry.precision),
                *manufactured_on,
                actor,
                record,
            )
            .await
            .map_err(|e| match e {
                LotError::Mismatch => batch_mismatch(i),
                LotError::Other(e) => e,
            })?,
        };
        out.push(Resolved {
            index: i,
            location: line.location_id,
            sku: line.sku_id,
            batch,
            bucket: line.bucket,
            quantity,
            entered_quantity: i64::try_from(entered)
                .map_err(|_| line_field(i, "quantity", "is too large"))?,
            entered_unit: line.unit.as_str().to_owned(),
            factor,
        });
    }
    Ok(out)
}

async fn find_lot(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
    lot: &str,
) -> Result<Option<PgRow>, LotError> {
    sqlx::query(
        "SELECT id, expires_on, expiry_precision::text AS expiry_precision FROM batches
         WHERE organization_id = $1 AND sku_id = $2 AND lot_key = batch_lot_key($3)",
    )
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .bind(lot)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| LotError::Other(db(e)))
}

enum LotError {
    Mismatch,
    Other(AppError),
}

/// The SKU's batch for a printed lot: recorded on first receipt (when `record`), the same
/// batch when the lot and expiry match, refused when the expiry differs.
async fn lot_batch(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
    (lot, expires_on, precision): (&str, Date, ExpiryPrecision),
    manufactured_on: Option<Date>,
    actor: UserId,
    record: bool,
) -> Result<Option<BatchId>, LotError> {
    let matches = |row: &PgRow| -> Result<BatchId, LotError> {
        let stored_on: Date = row
            .try_get("expires_on")
            .map_err(|e| LotError::Other(db(e)))?;
        let stored_precision: String = row
            .try_get("expiry_precision")
            .map_err(|e| LotError::Other(db(e)))?;
        if stored_on != expires_on || stored_precision != precision.as_str() {
            return Err(LotError::Mismatch);
        }
        Ok(BatchId::from_uuid(
            row.try_get("id").map_err(|e| LotError::Other(db(e)))?,
        ))
    };
    if let Some(row) = find_lot(conn, org, sku, lot).await? {
        return matches(&row).map(Some);
    }
    if !record {
        return Ok(None);
    }
    // A concurrent first receipt of the same lot: wait for it, then use its batch.
    let inserted: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO batches (id, organization_id, sku_id, lot_number, expires_on,
             expiry_precision, manufactured_on, created_by)
         VALUES ($1, $2, $3, $4, $5, $6::expiry_precision, $7, $8)
         ON CONFLICT (organization_id, sku_id, lot_key) DO NOTHING
         RETURNING id",
    )
    .bind(Uuid::now_v7())
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .bind(lot)
    .bind(expires_on)
    .bind(precision.as_str())
    .bind(manufactured_on)
    .bind(actor.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| match constraint(&e) {
        Some((_, name)) if name == "batches_made_before_expiry" => LotError::Other(
            AppError::field("manufactured_on", "must be before the expiry"),
        ),
        _ => LotError::Other(db(e)),
    })?;
    match inserted {
        Some(id) => Ok(Some(BatchId::from_uuid(id))),
        None => match find_lot(conn, org, sku, lot).await? {
            Some(row) => matches(&row).map(Some),
            None => Err(LotError::Other(AppError::internal(
                "a lot vanished while recording it",
            ))),
        },
    }
}

/// Lines that take stock or make it available must not use an expired batch.
async fn check_expiry(
    conn: &mut PgConnection,
    kind: PostingKind,
    site: BranchId,
    lines: &[(usize, BatchId, StockBucket, i64)],
) -> AppResult<()> {
    for (i, batch, bucket, quantity) in lines {
        let guarded =
            kind == PostingKind::Issue || (*bucket == StockBucket::Available && *quantity > 0);
        if !guarded {
            continue;
        }
        let expired: Option<bool> = sqlx::query_scalar("SELECT batch_expired($1, $2)")
            .bind(batch.as_uuid())
            .bind(site.as_uuid())
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
        if expired != Some(false) {
            return Err(batch_expired(*i));
        }
    }
    Ok(())
}

/// Inserts the posting (the database numbers it for the site).
#[allow(clippy::too_many_arguments)]
async fn insert_posting(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    actor: UserId,
    site: BranchId,
    kind: PostingKind,
    source: &PostingSource,
    reason: Option<&str>,
    reverses: Option<PostingId>,
) -> AppResult<PostingId> {
    let id = PostingId::new();
    let session = match &meta.actor {
        medina_application::context::Actor::User { session_id, .. } => session_id.clone(),
        medina_application::context::Actor::OperatorCli { .. }
        | medina_application::context::Actor::Service { .. } => None,
    };
    sqlx::query(
        "INSERT INTO inventory_postings (id, organization_id, branch_id, kind, source_type,
             source_id, reason, reverses_posting_id, posted_by, session_id, request_id)
         VALUES ($1, $2, $3, $4::posting_kind, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(site.as_uuid())
    .bind(kind.as_str())
    .bind(&source.kind)
    .bind(source.id)
    .bind(reason)
    .bind(reverses.map(|r| r.as_uuid()))
    .bind(actor.as_uuid())
    .bind(session)
    .bind(&meta.request_id)
    .execute(&mut *conn)
    .await
    // The source lock makes these unreachable; the constraints stay the last word.
    .map_err(|e| match constraint(&e) {
        Some((_, name)) if name == "inventory_postings_reversed_once" => already_reversed(),
        Some((_, name)) if name == "inventory_postings_source_once" => source_already_posted(),
        _ => db(e),
    })?;
    Ok(id)
}

/// One entry to write: line number, balance key and quantities.
struct EntryRow {
    line_no: i16,
    location: LocationId,
    sku: SkuId,
    batch: BatchId,
    bucket: StockBucket,
    quantity: i64,
    entered_quantity: i64,
    entered_unit: String,
    sku_uom_id: Option<SkuUomId>,
    numerator: i64,
    denominator: i64,
}

/// Takes the stock lock of every SKU whose available stock the entries take (SKU order), then
/// locks the balances they take from, in key order, checks they hold enough and leave what is
/// reserved (ADR 0015), then writes every entry in key order (the database updates the
/// balances and re-checks both).
async fn write_entries(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
    posting: PostingId,
    mut entries: Vec<EntryRow>,
) -> AppResult<()> {
    entries.sort_by_key(|e| (e.location, e.sku, e.batch, e.bucket));
    let taking: BTreeSet<SkuId> = entries
        .iter()
        .filter(|e| e.quantity < 0 && e.bucket == StockBucket::Available)
        .map(|e| e.sku)
        .collect();
    for sku in &taking {
        lock_stock(&mut *conn, org, site, *sku).await?;
    }
    for e in entries.iter().filter(|e| e.quantity < 0) {
        let on_hand: Option<i64> = sqlx::query_scalar(
            "SELECT quantity FROM stock_balances
             WHERE organization_id = $1 AND location_id = $2 AND sku_id = $3
               AND batch_id = $4 AND bucket = $5::stock_bucket
             FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(e.location.as_uuid())
        .bind(e.sku.as_uuid())
        .bind(e.batch.as_uuid())
        .bind(e.bucket.as_str())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
        let on_hand = on_hand.unwrap_or(0);
        let line = usize::try_from(e.line_no - 1).unwrap_or(0);
        if on_hand < -e.quantity {
            return Err(insufficient_stock(line, e.bucket, on_hand, -e.quantity));
        }
        if e.bucket == StockBucket::Available {
            let reserved = balance_reserved(&mut *conn, org, e.location, e.sku, e.batch).await?;
            if on_hand + e.quantity < reserved {
                return Err(stock_reserved(Some(format!(
                    "line {}: {on_hand} base units available at this location and batch, \
                     {reserved} of them reserved for orders, {} needed",
                    line + 1,
                    -e.quantity
                ))));
            }
        }
    }
    for e in &entries {
        sqlx::query(
            "INSERT INTO inventory_entries (posting_id, line_no, organization_id, branch_id,
                 location_id, sku_id, batch_id, bucket, quantity, entered_quantity, entered_unit,
                 sku_uom_id, factor_numerator, factor_denominator)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8::stock_bucket, $9, $10, $11, $12, $13, $14)",
        )
        .bind(posting.as_uuid())
        .bind(e.line_no)
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .bind(e.location.as_uuid())
        .bind(e.sku.as_uuid())
        .bind(e.batch.as_uuid())
        .bind(e.bucket.as_str())
        .bind(e.quantity)
        .bind(e.entered_quantity)
        .bind(&e.entered_unit)
        .bind(e.sku_uom_id.map(|u| u.as_uuid()))
        .bind(i32::try_from(e.numerator).map_err(AppError::internal)?)
        .bind(i32::try_from(e.denominator).map_err(AppError::internal)?)
        .execute(&mut *conn)
        .await
        .map_err(ledger_error)?;
    }
    Ok(())
}

/// The posting's balance changes, comparable with another posting's.
fn shape(
    lines: impl Iterator<Item = (LocationId, SkuId, Option<BatchId>, StockBucket, i64)>,
) -> BTreeMap<(LocationId, SkuId, Option<BatchId>, StockBucket), i64> {
    lines.map(|(l, s, b, k, q)| ((l, s, b, k), q)).collect()
}

fn actor_user(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("stock is posted by a signed-in person".into()))
}

async fn finish(
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    meta: &CommandMeta,
    scope: &str,
    posting: &Posting,
) -> AppResult<()> {
    complete(&mut tx, meta, scope, posting).await?;
    commit_ledger(tx).await
}

/// Warehouse plan section 8 and 6 (Phase 4): a bucket move changes status only as allowed,
/// and out of quarantine or hold for sale or rejection only through a quality decision; a
/// receipt or bin move puts stock only into a zone that takes its status.
async fn check_statuses<K: Ord + Clone>(
    conn: &mut PgConnection,
    posting: &NewPosting,
    lines: &[Resolved],
    keyed: &[(K, StockBucket, i64)],
) -> AppResult<()> {
    if posting.kind == PostingKind::BucketMove {
        for (from, to) in status_changes(keyed) {
            if !status_change_allowed(from, to) {
                return Err(AppError::Precondition {
                    code: "STATUS_CHANGE_NOT_ALLOWED",
                    message: format!(
                        "stock does not change from {} to {} (warehouse plan section 8)",
                        from.as_str(),
                        to.as_str()
                    ),
                });
            }
            if needs_quality_decision(from, to)
                && posting.source.kind != super::receiving::DECISION_SOURCE
            {
                return Err(AppError::Precondition {
                    code: "QA_DECISION_REQUIRED",
                    message: format!(
                        "stock leaves {} for {} only through a quality decision on its receipt",
                        from.as_str(),
                        to.as_str()
                    ),
                });
            }
        }
    }
    if matches!(posting.kind, PostingKind::Receipt | PostingKind::BinMove) {
        for l in lines.iter().filter(|l| l.quantity > 0) {
            let refused: Option<(String, String)> = sqlx::query_as(
                "SELECT code, zone_type FROM locations
                 WHERE id = $1 AND NOT zone_holds(zone_type, $2::stock_bucket)",
            )
            .bind(l.location.as_uuid())
            .bind(l.bucket.as_str())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?;
            if let Some((code, zone)) = refused {
                return Err(AppError::Precondition {
                    code: "ZONE_STATUS",
                    message: format!(
                        "line {}: {code} is a {zone} zone and takes no {} stock",
                        l.index + 1,
                        l.bucket.as_str()
                    ),
                });
            }
        }
    }
    // Storage rules (warehouse plan 11.5, Phase 5): the database checks them again at commit.
    if matches!(
        posting.kind,
        PostingKind::Receipt
            | PostingKind::BinMove
            | PostingKind::TransferReceipt
            | PostingKind::PickReturn
            | PostingKind::DeliveryReturn
    ) {
        for l in lines.iter().filter(|l| l.quantity > 0) {
            let refused: Option<(String, Option<String>)> = sqlx::query_as(
                "SELECT l.code, storage_refusal(l.organization_id, $2, l.id)
                 FROM locations l WHERE l.id = $1",
            )
            .bind(l.location.as_uuid())
            .bind(l.sku.as_uuid())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?;
            if let Some((code, Some(why))) = refused {
                return Err(storage_rule(l.index, &code, &why));
            }
        }
    }
    Ok(())
}

/// A line that would break a storage rule (plan 11.5 rules 2 and 3).
pub(crate) fn storage_rule(index: usize, code: &str, why: &str) -> AppError {
    AppError::Precondition {
        code: "STORAGE_RULE",
        message: format!("line {}: {code}: {why}", index + 1),
    }
}

/// Commits a transaction that posted stock; deferred ledger rules are checked here.
pub(crate) async fn commit_ledger(tx: sqlx::Transaction<'_, sqlx::Postgres>) -> AppResult<()> {
    tx.commit().await.map_err(|e| match constraint(&e) {
        Some((_, name)) if name == "inventory_postings_rules" => {
            AppError::internal(format!("a posting broke the ledger rules: {e}"))
        }
        _ => ledger_error(e),
    })
}

/// Posts `posting` inside the caller's transaction, after the caller has checked the
/// permission and claimed any idempotency key: the source lock, every line check, the
/// entries and the audit event. A source already posted with the same change returns that
/// posting. Commit with [`commit_ledger`] so deferred ledger rules map to errors.
pub(crate) async fn post_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    actor: UserId,
    posting: &NewPosting,
) -> AppResult<Posting> {
    let org = meta.organization_id;
    lock_source(&mut *conn, org, &posting.source.kind, posting.source.id).await?;
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM inventory_postings
         WHERE organization_id = $1 AND source_type = $2 AND source_id = $3",
    )
    .bind(org.as_uuid())
    .bind(&posting.source.kind)
    .bind(posting.source.id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    check_site(&mut *conn, org, posting.site).await?;
    let lines = resolve(&mut *conn, org, posting, actor, existing.is_none()).await?;

    // The same document again: the posting already made, if it is the same change.
    if let Some(existing) = existing {
        let found = load_posting(&mut *conn, org, PostingId::from_uuid(existing))
            .await?
            .ok_or_else(|| AppError::internal("a posting vanished"))?;
        let asked = shape(
            lines
                .iter()
                .map(|l| (l.location, l.sku, l.batch, l.bucket, l.quantity)),
        );
        let done = shape(found.lines.iter().map(|l| {
            (
                l.location_id,
                l.sku_id,
                Some(l.batch.id),
                l.bucket,
                l.quantity,
            )
        }));
        if found.kind != posting.kind || found.site != posting.site || asked != done {
            return Err(source_already_posted());
        }
        return Ok(found);
    }

    let keyed: Vec<_> = lines
        .iter()
        .map(|l| {
            Ok((
                (
                    l.location,
                    l.sku,
                    l.batch
                        .ok_or_else(|| AppError::internal("unrecorded batch"))?,
                ),
                l.bucket,
                l.quantity,
            ))
        })
        .collect::<AppResult<_>>()?;
    check_lines(posting.kind, &keyed).map_err(|e| AppError::field(e.field, e.message))?;
    if posting.kind == PostingKind::BinMove {
        let by_batch: Vec<_> = keyed
            .iter()
            .map(|((_, sku, batch), bucket, quantity)| ((*sku, *batch), *bucket, *quantity))
            .collect();
        check_bin_move(&by_batch).map_err(|e| AppError::field(e.field, e.message))?;
    }
    let expiry: Vec<_> = lines
        .iter()
        .zip(&keyed)
        .map(|(l, k)| (l.index, k.0.2, l.bucket, l.quantity))
        .collect();
    check_expiry(&mut *conn, posting.kind, posting.site, &expiry).await?;
    check_statuses(&mut *conn, posting, &lines, &keyed).await?;
    let pairs = lines.iter().map(|l| (l.location, l.sku)).collect();
    super::counts::check_frozen(&mut *conn, org, posting.kind, &pairs).await?;

    let reason = posting.reason.as_deref().map(str::trim);
    let id = insert_posting(
        &mut *conn,
        meta,
        actor,
        posting.site,
        posting.kind,
        &posting.source,
        reason,
        None,
    )
    .await?;
    let entries = lines
        .iter()
        .zip(&keyed)
        .map(|(l, k)| EntryRow {
            line_no: i16::try_from(l.index + 1).unwrap_or(i16::MAX),
            location: l.location,
            sku: l.sku,
            batch: k.0.2,
            bucket: l.bucket,
            quantity: l.quantity,
            entered_quantity: l.entered_quantity,
            entered_unit: l.entered_unit.clone(),
            sku_uom_id: l.factor.sku_uom_id,
            numerator: i64::from(l.factor.numerator),
            denominator: i64::from(l.factor.denominator),
        })
        .collect();
    write_entries(&mut *conn, org, posting.site, id, entries).await?;
    let posted = load_posting(&mut *conn, org, id)
        .await?
        .ok_or_else(|| AppError::internal("a posting vanished"))?;
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "inventory.posting.posted",
            object_type: "inventory_posting",
            object_id: Some(id.as_uuid()),
            reason,
            changes: json!({
                "kind": posted.kind,
                "site": posted.site,
                "site_seq": posted.site_seq,
                "source": posted.source,
                "lines": posted.lines.len(),
            }),
        },
    )
    .await?;
    Ok(posted)
}

impl InventoryStore for PgDirectory {
    async fn post(&self, meta: &CommandMeta, posting: &NewPosting) -> AppResult<Posting> {
        let actor = actor_user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, POST_SCOPE).await? {
            return Ok(done);
        }
        let posted = post_in(&mut tx, meta, actor, posting).await?;
        finish(tx, meta, POST_SCOPE, &posted).await?;
        Ok(posted)
    }

    async fn reverse(
        &self,
        meta: &CommandMeta,
        posting: PostingId,
        reason: &str,
    ) -> AppResult<Posting> {
        let actor = actor_user(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, REVERSE_SCOPE).await? {
            return Ok(done);
        }
        lock_source(&mut tx, org, REVERSAL_SOURCE, posting.as_uuid()).await?;
        let original = load_posting(&mut tx, org, posting)
            .await?
            .ok_or(AppError::NotFound("posting"))?;
        if original.kind == PostingKind::Reversal {
            return Err(AppError::InvalidState(
                "a reversal is not reversed; post an adjustment instead".into(),
            ));
        }
        let reversed: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM inventory_postings WHERE reverses_posting_id = $1)",
        )
        .bind(posting.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if reversed {
            return Err(already_reversed());
        }
        let expiry: Vec<_> = original
            .lines
            .iter()
            .enumerate()
            .map(|(i, l)| (i, l.batch.id, l.bucket, -l.quantity))
            .collect();
        check_expiry(&mut tx, PostingKind::Reversal, original.site, &expiry).await?;
        let pairs = original
            .lines
            .iter()
            .map(|l| (l.location_id, l.sku_id))
            .collect();
        super::counts::check_frozen(&mut tx, org, PostingKind::Reversal, &pairs).await?;
        let source = PostingSource {
            kind: REVERSAL_SOURCE.into(),
            id: posting.as_uuid(),
        };
        let id = insert_posting(
            &mut tx,
            meta,
            actor,
            original.site,
            PostingKind::Reversal,
            &source,
            Some(reason),
            Some(posting),
        )
        .await?;
        let entries = original
            .lines
            .iter()
            .map(|l| EntryRow {
                line_no: l.line_no,
                location: l.location_id,
                sku: l.sku_id,
                batch: l.batch.id,
                bucket: l.bucket,
                quantity: -l.quantity,
                entered_quantity: l.entered_quantity,
                entered_unit: l.entered_unit.clone(),
                sku_uom_id: l.sku_uom_id,
                numerator: i64::from(l.factor_numerator),
                denominator: i64::from(l.factor_denominator),
            })
            .collect();
        write_entries(&mut tx, org, original.site, id, entries).await?;
        // A reversed goods receipt takes its value back out of the SKUs' averages (BD-07).
        if original.source.kind == super::receiving::RECEIPT_SOURCE {
            super::costing::reverse_receipt_cost(
                &mut tx,
                meta,
                actor,
                GoodsReceiptId::from_uuid(original.source.id),
                id,
            )
            .await?;
        }
        let posted = load_posting(&mut tx, org, id)
            .await?
            .ok_or_else(|| AppError::internal("a posting vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "inventory.posting.reversed",
                object_type: "inventory_posting",
                object_id: Some(id.as_uuid()),
                reason: Some(reason),
                changes: json!({
                    "reverses": posting,
                    "site": posted.site,
                    "site_seq": posted.site_seq,
                    "lines": posted.lines.len(),
                }),
            },
        )
        .await?;
        finish(tx, meta, REVERSE_SCOPE, &posted).await?;
        Ok(posted)
    }

    async fn get_posting(
        &self,
        organization: OrganizationId,
        posting: PostingId,
    ) -> AppResult<Option<Posting>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_posting(&mut conn, organization, posting).await
    }

    async fn list_balances(
        &self,
        organization: OrganizationId,
        site: BranchId,
        filter: &BalanceFilter,
        after: Option<BalanceKey>,
        limit: u32,
    ) -> AppResult<Vec<StockBalance>> {
        // Expiry is judged at the local date of the site, as the posting rules do.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT s.location_id, l.code AS location_code, s.bucket::text AS bucket, s.quantity,
                    s.last_posting_id, s.updated_at,
                    b.expires_on <= (now() AT TIME ZONE br.timezone)::date AS expired,
                    CASE WHEN s.bucket = 'available' THEN COALESCE(r.reserved, 0) ELSE 0 END
                        ::bigint AS reserved,
                    {BATCH_COLUMNS}
             FROM stock_balances s
             JOIN locations l ON l.id = s.location_id
             JOIN batches b ON b.id = s.batch_id
             JOIN branches br ON br.id = s.branch_id
             LEFT JOIN stock_reserved r
                    ON r.organization_id = s.organization_id AND r.location_id = s.location_id
                   AND r.sku_id = s.sku_id AND r.batch_id = s.batch_id
             WHERE s.organization_id = $1 AND s.branch_id = $2
               AND ($3::uuid IS NULL OR s.sku_id = $3)
               AND ($4::uuid IS NULL OR s.location_id = $4)
               AND ($5::stock_bucket IS NULL OR s.bucket = $5::stock_bucket)
               AND ($6 OR s.quantity <> 0)
               AND ($7::uuid IS NULL
                    OR (s.sku_id, s.location_id, s.batch_id, s.bucket)
                       > ($7, $8, $9, $10::stock_bucket))
             ORDER BY s.sku_id, s.location_id, s.batch_id, s.bucket
             LIMIT $11"
        )))
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .bind(filter.sku.map(|s| s.as_uuid()))
        .bind(filter.location.map(|l| l.as_uuid()))
        .bind(filter.bucket.map(|b| b.as_str().to_owned()))
        .bind(filter.include_empty)
        .bind(after.map(|k| k.sku.as_uuid()))
        .bind(after.map(|k| k.location.as_uuid()))
        .bind(after.map(|k| k.batch.as_uuid()))
        .bind(after.map(|k| k.bucket.as_str().to_owned()))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(balance_row)
        .collect()
    }

    async fn list_postings(
        &self,
        organization: OrganizationId,
        site: BranchId,
        filter: &PostingFilter,
        before: Option<i64>,
        limit: u32,
    ) -> AppResult<Vec<PostingSummary>> {
        // Dates are judged at the site's local date, as expiry is.
        sqlx::query(
            "SELECT p.id, p.branch_id, p.site_seq, p.kind::text AS kind, p.source_type,
                    p.source_id, p.reason, p.reverses_posting_id, p.posted_by, u.display_name,
                    p.posted_at,
                    (SELECT r.id FROM inventory_postings r WHERE r.reverses_posting_id = p.id)
                        AS reversed_by,
                    (SELECT count(*) FROM inventory_entries e WHERE e.posting_id = p.id)
                        AS line_count,
                    (SELECT count(DISTINCT e.sku_id) FROM inventory_entries e
                      WHERE e.posting_id = p.id) AS sku_count,
                    COALESCE(shown.ids, '{}') AS sku_ids,
                    COALESCE(shown.codes, '{}') AS sku_codes,
                    COALESCE(shown.labels, '{}') AS sku_labels,
                    sc.id AS count_id, sc.reference AS count_reference
             FROM inventory_postings p
             JOIN branches br ON br.id = p.branch_id
             LEFT JOIN stock_count_postings scp ON scp.posting_id = p.id
             LEFT JOIN stock_counts sc ON sc.id = scp.count_id
             JOIN users u ON u.id = p.posted_by
             LEFT JOIN LATERAL (
                 SELECT array_agg(x.id ORDER BY x.stock_code) AS ids,
                        array_agg(x.stock_code ORDER BY x.stock_code) AS codes,
                        array_agg(x.display_label ORDER BY x.stock_code) AS labels
                 FROM (SELECT DISTINCT k.id, k.stock_code, k.display_label
                       FROM inventory_entries e JOIN skus k ON k.id = e.sku_id
                       WHERE e.posting_id = p.id
                       ORDER BY k.stock_code
                       LIMIT $6) x
             ) shown ON true
             WHERE p.organization_id = $1 AND p.branch_id = $2
               AND ($3::posting_kind IS NULL OR p.kind = $3::posting_kind)
               AND ($4::bigint IS NULL OR p.site_seq < $4)
               AND ($7::uuid IS NULL OR EXISTS (
                        SELECT 1 FROM inventory_entries e
                        WHERE e.posting_id = p.id AND e.sku_id = $7))
               AND ($8::date IS NULL OR (p.posted_at AT TIME ZONE br.timezone)::date >= $8)
               AND ($9::date IS NULL OR (p.posted_at AT TIME ZONE br.timezone)::date <= $9)
               AND ($10::text IS NULL OR p.source_type = $10)
             ORDER BY p.site_seq DESC
             LIMIT $5",
        )
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .bind(filter.kind.map(|k| k.as_str().to_owned()))
        .bind(before)
        .bind(i64::from(limit))
        .bind(POSTING_SKUS_SHOWN)
        .bind(filter.sku.map(|k| k.as_uuid()))
        .bind(filter.from)
        .bind(filter.to)
        .bind(filter.source_type.as_deref())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(summary_row)
        .collect()
    }

    async fn sku_stock(
        &self,
        organization: OrganizationId,
        site: BranchId,
        skus: &[SkuId],
    ) -> AppResult<Vec<(SkuId, SkuStock)>> {
        let ids: Vec<Uuid> = skus.iter().map(|s| s.as_uuid()).collect();
        // Expiry is judged at the local date of the site, as the posting rules do.
        sqlx::query(
            "SELECT s.sku_id,
                    COALESCE(sum(s.quantity) FILTER (
                        WHERE s.bucket = 'available' AND location_sellable(s.location_id)
                          AND b.expires_on > (now() AT TIME ZONE br.timezone)::date), 0)::bigint
                        AS available,
                    sum(s.quantity)::bigint AS on_hand,
                    COALESCE((SELECT sum(r.reserved) FROM stock_reserved r
                              WHERE r.organization_id = $1 AND r.branch_id = $2
                                AND r.sku_id = s.sku_id), 0)::bigint AS reserved
             FROM stock_balances s
             JOIN batches b ON b.id = s.batch_id
             JOIN branches br ON br.id = s.branch_id
             WHERE s.organization_id = $1 AND s.branch_id = $2 AND s.sku_id = ANY($3)
             GROUP BY s.sku_id",
        )
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok((
                SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
                SkuStock {
                    available: r.try_get("available").map_err(db)?,
                    on_hand: r.try_get("on_hand").map_err(db)?,
                    reserved: r.try_get("reserved").map_err(db)?,
                },
            ))
        })
        .collect()
    }

    async fn ledger_differences(
        &self,
        organization: OrganizationId,
        site: BranchId,
    ) -> AppResult<Vec<LedgerDifference>> {
        sqlx::query(
            "SELECT d.location_id, d.sku_id, d.batch_id, d.bucket::text AS bucket,
                    d.ledger_quantity::text AS ledger_quantity, d.balance_quantity
             FROM stock_ledger_differences($1) d
             JOIN locations l ON l.id = d.location_id
             WHERE l.organization_id = $1 AND l.branch_id = $2
             ORDER BY d.sku_id, d.location_id, d.batch_id, d.bucket",
        )
        .bind(organization.as_uuid())
        .bind(site.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            let bucket: String = r.try_get("bucket").map_err(db)?;
            let ledger: String = r.try_get("ledger_quantity").map_err(db)?;
            Ok(LedgerDifference {
                location_id: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
                sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
                batch_id: BatchId::from_uuid(r.try_get("batch_id").map_err(db)?),
                bucket: stored(&bucket)?,
                ledger_quantity: stored(&ledger)?,
                balance_quantity: r.try_get("balance_quantity").map_err(db)?,
            })
        })
        .collect()
    }
}
