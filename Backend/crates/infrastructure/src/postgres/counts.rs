//! Stock count store (stock take; plan `stock-take`, ADR 0018): start with the scope and the
//! sheet, blind counts with the balance snapshotted on each save, found stock, submit,
//! recount, approval that posts the variances (≤500-line `count` postings) and the Stock
//! journal entry in one transaction, cancel, lift the freeze.

use std::collections::{BTreeMap, BTreeSet};

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::counts::COUNT_SOURCE;
use medina_application::inventory::line_factor;
use medina_application::ports::catalogue::ApprovedUnit;
use medina_application::ports::counts::{
    ApprovedLine, CountCommand, CountFilter, CountLine, CountLocation, CountSku, CountStore,
    Entered, FoundBatch, FoundLine, LineCount, NewCount, SaveCount, StockCount, StockCountSummary,
};
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::naming::StockCode;
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::finance::entry::EntryDraft;
use medina_domain::inventory::counts::{CountStatus, MAX_SHEET_LINES, chunks, reference};
use medina_domain::inventory::{Expiry, MAX_LINES, PostingKind, StockBucket};
use medina_domain::sales::orders::order_code;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BatchId, BranchId, FinanceEntryId, LocationId, OrganizationId, PostingId, SkuId, SkuUomId,
    StockCountId, StockCountLineId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::catalogue::approved_uom;
use super::finance::post_in as post_entry;
use super::inventory::{commit_ledger, post_in as post_stock};
use super::reservations::lock_stock;
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db,
};

const START_SCOPE: &str = "inventory.count.start";
const SAVE_SCOPE: &str = "inventory.count.save";
const ADD_SCOPE: &str = "inventory.count.add";
const STEP_SCOPE: &str = "inventory.count.step";

/// Errors the database raises for count rules, as callers should see them.
fn count_db(e: sqlx::Error) -> AppError {
    let message = e
        .as_database_error()
        .map(|d| d.message().to_owned())
        .unwrap_or_default();
    match constraint(&e) {
        Some((_, c)) if c == "stock_counts_one_open" => scope_open(None),
        Some((_, c)) if c == "stock_counts_four_eyes" => AppError::SelfApproval,
        Some((_, c)) if c == "stock_counts_fixed" || c == "stock_count_lines_fixed" => {
            AppError::InvalidState(message)
        }
        Some((_, c)) if c == "stock_count_lines_one_per_balance" => line_exists(None),
        Some((_, c)) if c == "stock_count_locations_countable" => {
            AppError::field("location_ids", message)
        }
        Some((_, c)) if c == "stock_frozen" => frozen(&message),
        _ => db(e),
    }
}

fn scope_open(other: Option<&str>) -> AppError {
    AppError::Precondition {
        code: "COUNT_SCOPE_OPEN",
        message: match other {
            Some(r) => format!(
                "{r} is still open over some of these locations and SKUs: a location and SKU \
                 is in one open count at a time"
            ),
            None => "a location and SKU is in one open count at a time".into(),
        },
    }
}

fn line_exists(line_no: Option<i32>) -> AppError {
    AppError::Duplicate {
        code: "COUNT_LINE_EXISTS",
        message: match line_no {
            Some(n) => format!("this stock is already line {n} of the count: count it there"),
            None => "this stock is already a line of the count: count it there".into(),
        },
    }
}

pub(crate) fn frozen(message: &str) -> AppError {
    AppError::Precondition {
        code: "STOCK_FROZEN",
        message: format!(
            "{message}: wait until the count is approved or cancelled, or ask its reviewer to \
             lift the freeze"
        ),
    }
}

fn user(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("stock is counted by a signed-in person".into()))
}

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse()
        .map_err(|e| AppError::internal(format!("stored count data is invalid: {e}")))
}

fn stock_code(n: i64) -> AppResult<StockCode> {
    u64::try_from(n)
        .map_err(AppError::internal)
        .and_then(|n| StockCode::from_sequence(n).map_err(AppError::internal))
}

fn uid<T>(r: &PgRow, column: &str, f: fn(Uuid) -> T) -> AppResult<Option<T>> {
    Ok(r.try_get::<Option<Uuid>, _>(column).map_err(db)?.map(f))
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

const LINE_SELECT: &str = "SELECT l.id, l.line_no, l.location_id, loc.code AS location_code,
        l.sku_id, k.stock_code, k.display_label, k.base_unit, l.batch_id,
        COALESCE(b.lot_number, l.lot_number) AS lot_number,
        COALESCE(b.expires_on, l.expires_on) AS expires_on,
        l.bucket::text AS bucket_text, l.on_sheet, l.round, l.counted_base, l.entered_quantity,
        l.entered_unit, l.counted_by, cu.display_name AS counted_by_name, l.counted_at,
        l.expected_base, l.balance_posting_id, l.reason, l.posted_quantity, l.version,
        COALESCE(sb.quantity, 0) AS current_base, sb.last_posting_id AS current_posting_id,
        CASE WHEN l.bucket = 'available' AND COALESCE(l.batch_id, fb.id) IS NOT NULL
             THEN balance_reserved(l.organization_id, l.location_id, l.sku_id,
                                   COALESCE(l.batch_id, fb.id))
             ELSE 0 END AS reserved,
        COALESCE(bc.average_cost, sc.average_cost)::text AS unit_cost,
        (SELECT h.counted_by FROM stock_count_line_counts h
         WHERE h.line_id = l.id AND h.round < l.round
         ORDER BY h.round DESC, h.counted_at DESC LIMIT 1) AS previous_counter
    FROM stock_count_lines l
    JOIN locations loc ON loc.id = l.location_id
    JOIN skus k ON k.id = l.sku_id
    LEFT JOIN batches b ON b.id = l.batch_id
    LEFT JOIN batches fb ON l.batch_id IS NULL AND fb.organization_id = l.organization_id
         AND fb.sku_id = l.sku_id AND fb.lot_key = batch_lot_key(l.lot_number)
    LEFT JOIN stock_balances sb ON sb.organization_id = l.organization_id
         AND sb.location_id = l.location_id AND sb.sku_id = l.sku_id
         AND sb.batch_id = COALESCE(l.batch_id, fb.id) AND sb.bucket = l.bucket
    LEFT JOIN users cu ON cu.id = l.counted_by
    LEFT JOIN sku_costs sc ON sc.organization_id = l.organization_id AND sc.sku_id = l.sku_id
    LEFT JOIN branch_sku_costs bc ON bc.organization_id = l.organization_id
         AND bc.branch_id = l.branch_id AND bc.sku_id = l.sku_id";

fn line_row(r: &PgRow, history: Vec<LineCount>) -> AppResult<CountLine> {
    let bucket: String = r.try_get("bucket_text").map_err(db)?;
    let cost: Option<String> = r.try_get("unit_cost").map_err(db)?;
    Ok(CountLine {
        id: StockCountLineId::from_uuid(r.try_get("id").map_err(db)?),
        line_no: r.try_get("line_no").map_err(db)?,
        location_id: LocationId::from_uuid(r.try_get("location_id").map_err(db)?),
        location_code: r.try_get("location_code").map_err(db)?,
        sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
        stock_code: stock_code(r.try_get("stock_code").map_err(db)?)?,
        sku_label: r.try_get("display_label").map_err(db)?,
        base_unit: r.try_get("base_unit").map_err(db)?,
        batch_id: uid(r, "batch_id", BatchId::from_uuid)?,
        lot_number: r.try_get("lot_number").map_err(db)?,
        expires_on: r.try_get("expires_on").map_err(db)?,
        bucket: stored(&bucket)?,
        on_sheet: r.try_get("on_sheet").map_err(db)?,
        round: r.try_get("round").map_err(db)?,
        counted_base: r.try_get("counted_base").map_err(db)?,
        entered_quantity: r.try_get("entered_quantity").map_err(db)?,
        entered_unit: r.try_get("entered_unit").map_err(db)?,
        counted_by: uid(r, "counted_by", UserId::from_uuid)?,
        counted_by_name: r.try_get("counted_by_name").map_err(db)?,
        counted_at: r.try_get("counted_at").map_err(db)?,
        previous_counter: uid(r, "previous_counter", UserId::from_uuid)?,
        expected_base: r.try_get("expected_base").map_err(db)?,
        variance: None,
        moved_since_counted: None,
        current_base: Some(r.try_get("current_base").map_err(db)?),
        reserved: Some(r.try_get("reserved").map_err(db)?),
        reserved_shortfall: None,
        unit_cost: cost
            .as_deref()
            .map(Decimal::from_str_exact)
            .transpose()
            .map_err(AppError::internal)?,
        value: None,
        reason: r.try_get("reason").map_err(db)?,
        posted_quantity: r.try_get("posted_quantity").map_err(db)?,
        history,
        version: r.try_get("version").map_err(db)?,
        balance_posting_id: uid(r, "balance_posting_id", PostingId::from_uuid)?,
        current_posting_id: uid(r, "current_posting_id", PostingId::from_uuid)?,
    })
}

/// Every count saved on the count's lines (or one line), by line, oldest first.
async fn history_of(
    conn: &mut PgConnection,
    count: StockCountId,
    line: Option<StockCountLineId>,
) -> AppResult<BTreeMap<Uuid, Vec<LineCount>>> {
    let rows = sqlx::query(
        "SELECT h.line_id, h.round, h.counted_base, h.entered_quantity, h.entered_unit,
                h.expected_base, h.counted_by, u.display_name, h.counted_at
         FROM stock_count_line_counts h JOIN users u ON u.id = h.counted_by
         WHERE h.count_id = $1 AND ($2::uuid IS NULL OR h.line_id = $2)
         ORDER BY h.counted_at, h.round",
    )
    .bind(count.as_uuid())
    .bind(line.map(|l| l.as_uuid()))
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut out: BTreeMap<Uuid, Vec<LineCount>> = BTreeMap::new();
    for r in &rows {
        out.entry(r.try_get("line_id").map_err(db)?)
            .or_default()
            .push(LineCount {
                round: r.try_get("round").map_err(db)?,
                counted_base: r.try_get("counted_base").map_err(db)?,
                entered_quantity: r.try_get("entered_quantity").map_err(db)?,
                entered_unit: r.try_get("entered_unit").map_err(db)?,
                expected_base: Some(r.try_get("expected_base").map_err(db)?),
                counted_by: UserId::from_uuid(r.try_get("counted_by").map_err(db)?),
                counted_by_name: r.try_get("display_name").map_err(db)?,
                counted_at: r.try_get("counted_at").map_err(db)?,
            });
    }
    Ok(out)
}

async fn lines_of(
    conn: &mut PgConnection,
    count: StockCountId,
    line: Option<StockCountLineId>,
) -> AppResult<Vec<CountLine>> {
    let mut history = history_of(conn, count, line).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{LINE_SELECT} WHERE l.count_id = $1 AND ($2::uuid IS NULL OR l.id = $2)
         ORDER BY l.line_no"
    )))
    .bind(count.as_uuid())
    .bind(line.map(|l| l.as_uuid()))
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        let id: Uuid = r.try_get("id").map_err(db)?;
        line_row(r, history.remove(&id).unwrap_or_default())
    })
    .collect()
}

const COUNT_SELECT: &str = "SELECT c.id, c.branch_id, br.code AS branch_code,
        br.name AS branch_name, c.number, c.reference, c.status::text AS status_text,
        c.all_locations, c.all_skus, c.frozen AS freeze,
        (c.frozen AND c.freeze_lifted_at IS NULL AND c.status IN ('counting', 'submitted'))
            AS frozen_now,
        c.note, c.created_by, cu.display_name AS created_by_name, c.created_at,
        c.submitted_by, su.display_name AS submitted_by_name, c.submitted_at,
        c.approved_by, au.display_name AS approved_by_name, c.approved_at, c.finance_entry_id,
        c.cancelled_by, xu.display_name AS cancelled_by_name, c.cancelled_at, c.cancel_reason,
        c.freeze_lifted_by, fu.display_name AS freeze_lifted_by_name, c.freeze_lifted_at,
        c.freeze_lift_reason, c.version
    FROM stock_counts c
    JOIN branches br ON br.id = c.branch_id
    JOIN users cu ON cu.id = c.created_by
    LEFT JOIN users su ON su.id = c.submitted_by
    LEFT JOIN users au ON au.id = c.approved_by
    LEFT JOIN users xu ON xu.id = c.cancelled_by
    LEFT JOIN users fu ON fu.id = c.freeze_lifted_by";

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: StockCountId,
) -> AppResult<Option<StockCount>> {
    let Some(r) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{COUNT_SELECT} WHERE c.organization_id = $1 AND c.id = $2"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let locations = sqlx::query(
        "SELECT l.id, l.code, l.name FROM stock_count_locations s
         JOIN locations l ON l.id = s.location_id
         WHERE s.count_id = $1 ORDER BY l.code",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(CountLocation {
            id: LocationId::from_uuid(r.try_get("id").map_err(db)?),
            code: r.try_get("code").map_err(db)?,
            name: r.try_get("name").map_err(db)?,
        })
    })
    .collect::<AppResult<Vec<_>>>()?;
    let skus = sqlx::query(
        "SELECT k.id, k.stock_code, k.display_label FROM stock_count_skus s
         JOIN skus k ON k.id = s.sku_id
         WHERE s.count_id = $1 ORDER BY k.stock_code",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(CountSku {
            id: SkuId::from_uuid(r.try_get("id").map_err(db)?),
            stock_code: stock_code(r.try_get("stock_code").map_err(db)?)?,
            label: r.try_get("display_label").map_err(db)?,
        })
    })
    .collect::<AppResult<Vec<_>>>()?;
    let lines = lines_of(conn, id, None).await?;
    let counters: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT counted_by FROM stock_count_line_counts WHERE count_id = $1
         ORDER BY counted_by",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let postings: Vec<Uuid> = sqlx::query_scalar(
        "SELECT posting_id FROM stock_count_postings WHERE count_id = $1 ORDER BY chunk_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let status: String = r.try_get("status_text").map_err(db)?;
    Ok(Some(StockCount {
        id,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_code: r.try_get("branch_code").map_err(db)?,
        branch_name: r.try_get("branch_name").map_err(db)?,
        number: r.try_get("number").map_err(db)?,
        reference: r.try_get("reference").map_err(db)?,
        status: stored(&status)?,
        all_locations: r.try_get("all_locations").map_err(db)?,
        all_skus: r.try_get("all_skus").map_err(db)?,
        freeze: r.try_get("freeze").map_err(db)?,
        frozen: r.try_get("frozen_now").map_err(db)?,
        note: r.try_get("note").map_err(db)?,
        created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
        created_by_name: r.try_get("created_by_name").map_err(db)?,
        created_at: r.try_get("created_at").map_err(db)?,
        submitted_by: uid(&r, "submitted_by", UserId::from_uuid)?,
        submitted_by_name: r.try_get("submitted_by_name").map_err(db)?,
        submitted_at: r.try_get("submitted_at").map_err(db)?,
        approved_by: uid(&r, "approved_by", UserId::from_uuid)?,
        approved_by_name: r.try_get("approved_by_name").map_err(db)?,
        approved_at: r.try_get("approved_at").map_err(db)?,
        finance_entry_id: uid(&r, "finance_entry_id", FinanceEntryId::from_uuid)?,
        cancelled_by: uid(&r, "cancelled_by", UserId::from_uuid)?,
        cancelled_by_name: r.try_get("cancelled_by_name").map_err(db)?,
        cancelled_at: r.try_get("cancelled_at").map_err(db)?,
        cancel_reason: r.try_get("cancel_reason").map_err(db)?,
        freeze_lifted_by: uid(&r, "freeze_lifted_by", UserId::from_uuid)?,
        freeze_lifted_by_name: r.try_get("freeze_lifted_by_name").map_err(db)?,
        freeze_lifted_at: r.try_get("freeze_lifted_at").map_err(db)?,
        freeze_lift_reason: r.try_get("freeze_lift_reason").map_err(db)?,
        locations,
        skus,
        lines,
        counters: counters.into_iter().map(UserId::from_uuid).collect(),
        postings: postings.into_iter().map(PostingId::from_uuid).collect(),
        version: r.try_get("version").map_err(db)?,
    }))
}

async fn must_load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: StockCountId,
) -> AppResult<StockCount> {
    load(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("stock count"))
}

async fn must_line(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: StockCountId,
    line: StockCountLineId,
) -> AppResult<(CountStatus, CountLine)> {
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status::text FROM stock_counts WHERE organization_id = $1 AND id = $2",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    let status = status.ok_or(AppError::NotFound("stock count"))?;
    let line = lines_of(conn, id, Some(line))
        .await?
        .pop()
        .ok_or(AppError::NotFound("count line"))?;
    Ok((stored(&status)?, line))
}

// ---------------------------------------------------------------------------
// Writing helpers
// ---------------------------------------------------------------------------

async fn audit(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &'static str,
    id: StockCountId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "stock_count",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

/// Serializes the counts of one site (as the scope check at commit does).
async fn lock_site(conn: &mut PgConnection, org: OrganizationId, site: BranchId) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!(
            "stock_count_site:{}:{}",
            org.as_uuid(),
            site.as_uuid()
        ))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    Ok(())
}

/// The count's site, status and version, locked (`FOR UPDATE`, or `FOR SHARE` for line
/// saves, which may run side by side).
async fn lock(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: StockCountId,
    share: bool,
) -> AppResult<(BranchId, CountStatus, i32)> {
    let r = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT branch_id, status::text AS status_text, version FROM stock_counts
         WHERE organization_id = $1 AND id = $2 FOR {}",
        if share { "SHARE" } else { "UPDATE" }
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("stock count"))?;
    let status: String = r.try_get("status_text").map_err(db)?;
    Ok((
        BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        stored(&status)?,
        r.try_get("version").map_err(db)?,
    ))
}

fn wrong_status(status: CountStatus, step: &str) -> AppError {
    AppError::InvalidState(format!("a {status} count can't be {step}"))
}

/// A count as entered, in base units: `(base, entered quantity, unit, unit version)`.
async fn convert(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
    entered: &Entered,
) -> AppResult<(i64, i64, String, Option<SkuUomId>)> {
    let base_unit: String =
        sqlx::query_scalar("SELECT base_unit FROM skus WHERE organization_id = $1 AND id = $2")
            .bind(org.as_uuid())
            .bind(sku.as_uuid())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?
            .ok_or_else(|| AppError::field("sku_id", "no such SKU"))?;
    let unit = entered
        .unit
        .as_ref()
        .map(|u| u.as_str().to_owned())
        .unwrap_or_else(|| base_unit.clone());
    let approved = if unit == base_unit {
        None
    } else {
        approved_uom(conn, org, sku, &unit)
            .await?
            .map(|uom| ApprovedUnit {
                base_unit: base_unit.clone(),
                uom,
            })
    };
    if entered.quantity == 0 {
        if unit != base_unit && approved.is_none() {
            return Err(AppError::field(
                "unit",
                format!("the SKU has no approved unit `{unit}`"),
            ));
        }
        return Ok((0, 0, unit, approved.map(|a| a.uom.id)));
    }
    let entered_qty = u64::try_from(entered.quantity).map_err(AppError::internal)?;
    let factor = line_factor(
        0,
        PostingKind::Count,
        &base_unit,
        &unit,
        approved.as_ref(),
        entered_qty,
    )
    .map_err(|e| match e {
        AppError::Validation(fields) => AppError::Validation(
            fields
                .into_iter()
                .map(|mut f| {
                    f.field = f.field.trim_start_matches("lines[0].").to_owned();
                    f
                })
                .collect(),
        ),
        AppError::InvalidValue {
            code,
            field,
            message,
        } => AppError::InvalidValue {
            code,
            field: field.trim_start_matches("lines[0].").to_owned(),
            message,
        },
        other => other,
    })?;
    let base = i64::try_from(factor.base_quantity)
        .map_err(|_| AppError::field("quantity", "is larger than any stock can be"))?;
    Ok((base, entered.quantity, unit, factor.sku_uom_id))
}

/// The batch of a line: recorded, or the found lot once recorded.
async fn line_batch(
    conn: &mut PgConnection,
    line: StockCountLineId,
) -> AppResult<(Uuid, Uuid, Option<Uuid>, StockBucket, bool)> {
    let r = sqlx::query(
        "SELECT l.location_id, l.sku_id, COALESCE(l.batch_id, b.id) AS batch_id,
                l.bucket::text AS bucket_text, l.on_sheet
         FROM stock_count_lines l
         LEFT JOIN batches b ON l.batch_id IS NULL AND b.organization_id = l.organization_id
              AND b.sku_id = l.sku_id AND b.lot_key = batch_lot_key(l.lot_number)
         WHERE l.id = $1",
    )
    .bind(line.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let bucket: String = r.try_get("bucket_text").map_err(db)?;
    Ok((
        r.try_get("location_id").map_err(db)?,
        r.try_get("sku_id").map_err(db)?,
        r.try_get("batch_id").map_err(db)?,
        stored(&bucket)?,
        r.try_get("on_sheet").map_err(db)?,
    ))
}

/// The balance now (and its last posting): the expected quantity of a count saved now.
async fn snapshot(
    conn: &mut PgConnection,
    org: OrganizationId,
    (location, sku, batch, bucket): (Uuid, Uuid, Option<Uuid>, StockBucket),
) -> AppResult<(i64, Option<Uuid>)> {
    let Some(batch) = batch else {
        return Ok((0, None));
    };
    let r = sqlx::query(
        "SELECT quantity, last_posting_id FROM stock_balances
         WHERE organization_id = $1 AND location_id = $2 AND sku_id = $3 AND batch_id = $4
           AND bucket = $5::stock_bucket",
    )
    .bind(org.as_uuid())
    .bind(location)
    .bind(sku)
    .bind(batch)
    .bind(bucket.as_str())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    match r {
        Some(r) => Ok((
            r.try_get("quantity").map_err(db)?,
            r.try_get("last_posting_id").map_err(db)?,
        )),
        None => Ok((0, None)),
    }
}

/// Writes a count on a line and keeps it in the line's history.
#[allow(clippy::too_many_arguments)]
async fn record_count(
    conn: &mut PgConnection,
    org: OrganizationId,
    count: StockCountId,
    line: StockCountLineId,
    actor: UserId,
    (base, entered, unit, uom): (i64, i64, String, Option<SkuUomId>),
    (expected, posting): (i64, Option<Uuid>),
    bump: bool,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE stock_count_lines
         SET counted_base = $2, entered_quantity = $3, entered_unit = $4, sku_uom_id = $5,
             expected_base = $6, balance_posting_id = $7, counted_by = $8, counted_at = now(),
             version = version + $9
         WHERE id = $1",
    )
    .bind(line.as_uuid())
    .bind(base)
    .bind(entered)
    .bind(&unit)
    .bind(uom.map(|u| u.as_uuid()))
    .bind(expected)
    .bind(posting)
    .bind(actor.as_uuid())
    .bind(i32::from(bump))
    .execute(&mut *conn)
    .await
    .map_err(count_db)?;
    sqlx::query(
        "INSERT INTO stock_count_line_counts (line_id, count_id, organization_id, round,
             counted_base, entered_quantity, entered_unit, expected_base, balance_posting_id,
             counted_by)
         SELECT id, count_id, organization_id, round, $2, $3, $4, $5, $6, $7
         FROM stock_count_lines WHERE id = $1",
    )
    .bind(line.as_uuid())
    .bind(base)
    .bind(entered)
    .bind(&unit)
    .bind(expected)
    .bind(posting)
    .bind(actor.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(count_db)?;
    let _ = (org, count);
    Ok(())
}

/// The other open count over any of these locations and SKUs, if one exists.
async fn overlapping(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
    locations: &[Uuid],
    skus: Option<&[Uuid]>,
) -> AppResult<Option<String>> {
    sqlx::query_scalar(
        "SELECT o.reference FROM stock_counts o
         JOIN stock_count_locations ol ON ol.count_id = o.id
         WHERE o.organization_id = $1 AND o.branch_id = $2
           AND o.status IN ('counting', 'submitted') AND ol.location_id = ANY($3)
           AND ($4::uuid[] IS NULL OR o.all_skus OR EXISTS (
                    SELECT 1 FROM stock_count_skus os
                    WHERE os.count_id = o.id AND os.sku_id = ANY($4)))
         ORDER BY o.reference LIMIT 1",
    )
    .bind(org.as_uuid())
    .bind(site.as_uuid())
    .bind(locations)
    .bind(skus)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)
}

// ---------------------------------------------------------------------------
// Starting
// ---------------------------------------------------------------------------

async fn start_in(conn: &mut PgConnection, meta: &CommandMeta, new: &NewCount) -> AppResult<()> {
    let org = meta.organization_id;
    let actor = user(meta)?;
    let site =
        sqlx::query("SELECT code, active FROM branches WHERE organization_id = $1 AND id = $2")
            .bind(org.as_uuid())
            .bind(new.site.as_uuid())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?
            .ok_or(AppError::NotFound("branch"))?;
    if !site.try_get::<bool, _>("active").map_err(db)? {
        return Err(AppError::field("site_id", "the site is inactive"));
    }
    let branch_code: String = site.try_get("code").map_err(db)?;
    lock_site(conn, org, new.site).await?;

    // Locations: chosen ones of the site, or every active countable one.
    let all_locations = new.locations.is_empty();
    let asked: Vec<Uuid> = new.locations.iter().map(|l| l.as_uuid()).collect();
    let rows = sqlx::query(
        "SELECT id, branch_id, location_type::text AS kind, active FROM locations
         WHERE organization_id = $1
           AND (CASE WHEN $3 THEN branch_id = $2 AND active
                                  AND location_type NOT IN ('transit', 'dispatch')
                     ELSE id = ANY($4) END)",
    )
    .bind(org.as_uuid())
    .bind(new.site.as_uuid())
    .bind(all_locations)
    .bind(&asked)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut locations = Vec::with_capacity(rows.len());
    for r in &rows {
        let id: Uuid = r.try_get("id").map_err(db)?;
        let branch: Uuid = r.try_get("branch_id").map_err(db)?;
        let kind: String = r.try_get("kind").map_err(db)?;
        let active: bool = r.try_get("active").map_err(db)?;
        let at = || {
            asked
                .iter()
                .position(|a| *a == id)
                .map_or("location_ids".to_owned(), |i| format!("location_ids[{i}]"))
        };
        if branch != new.site.as_uuid() {
            return Err(AppError::field(at(), "not a location of the count's site"));
        }
        if !active {
            return Err(AppError::field(at(), "the location is inactive"));
        }
        if kind == "transit" || kind == "dispatch" {
            return Err(AppError::field(
                at(),
                "transit and dispatch staging are never counted",
            ));
        }
        locations.push(id);
    }
    if !all_locations && locations.len() != asked.len() {
        let i = asked
            .iter()
            .position(|a| !locations.contains(a))
            .unwrap_or(0);
        return Err(AppError::field(
            format!("location_ids[{i}]"),
            "no such location",
        ));
    }
    if locations.is_empty() {
        return Err(AppError::field(
            "location_ids",
            "the site has no active location to count",
        ));
    }
    locations.sort();

    // SKUs: chosen ones, those of chosen products and categories, or every SKU.
    let all_skus = new.skus.is_empty() && new.products.is_empty() && new.categories.is_empty();
    let skus: Option<Vec<Uuid>> = if all_skus {
        None
    } else {
        let asked: Vec<Uuid> = new.skus.iter().map(|s| s.as_uuid()).collect();
        let found: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM skus WHERE organization_id = $1 AND id = ANY($2)")
                .bind(org.as_uuid())
                .bind(&asked)
                .fetch_all(&mut *conn)
                .await
                .map_err(db)?;
        if let Some(i) = asked.iter().position(|a| !found.contains(a)) {
            return Err(AppError::field(format!("sku_ids[{i}]"), "no such SKU"));
        }
        let products: Vec<Uuid> = new.products.iter().map(|p| p.as_uuid()).collect();
        let categories: Vec<Uuid> = new.categories.iter().map(|c| c.as_uuid()).collect();
        let mut all: Vec<Uuid> = sqlx::query_scalar(
            "SELECT k.id FROM skus k
             LEFT JOIN product_profiles pp
                  ON pp.organization_id = k.organization_id AND pp.product_id = k.product_id
             WHERE k.organization_id = $1
               AND (k.id = ANY($2) OR k.product_id = ANY($3) OR pp.category_id = ANY($4))
             ORDER BY k.id",
        )
        .bind(org.as_uuid())
        .bind(&asked)
        .bind(&products)
        .bind(&categories)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        all.dedup();
        if all.is_empty() {
            return Err(AppError::field(
                "product_ids",
                "the chosen products and categories have no SKUs",
            ));
        }
        if all.len() > medina_domain::inventory::counts::MAX_SCOPE_ITEMS * 10 {
            return Err(AppError::field(
                "category_ids",
                "too many SKUs for one count",
            ));
        }
        Some(all)
    };
    if let Some(other) = overlapping(conn, org, new.site, &locations, skus.as_deref()).await? {
        return Err(scope_open(Some(&other)));
    }

    // The sheet: the scope's balances now.
    let sheet = sqlx::query(
        "SELECT sb.location_id, sb.sku_id, sb.batch_id, sb.bucket::text AS bucket_text
         FROM stock_balances sb
         JOIN locations l ON l.id = sb.location_id
         JOIN skus k ON k.id = sb.sku_id
         JOIN batches b ON b.id = sb.batch_id
         WHERE sb.organization_id = $1 AND sb.location_id = ANY($2) AND sb.quantity > 0
           AND ($3::uuid[] IS NULL OR sb.sku_id = ANY($3))
         ORDER BY l.code, k.stock_code, b.expires_on, b.lot_key, sb.bucket
         LIMIT $4",
    )
    .bind(org.as_uuid())
    .bind(&locations)
    .bind(skus.as_deref())
    .bind(i64::try_from(MAX_SHEET_LINES + 1).map_err(AppError::internal)?)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    if sheet.len() > MAX_SHEET_LINES {
        return Err(AppError::Precondition {
            code: "COUNT_TOO_LARGE",
            message: format!(
                "the scope holds more than {MAX_SHEET_LINES} balances: count it in parts \
                 (fewer locations or SKUs)"
            ),
        });
    }

    let number: i32 = sqlx::query_scalar(
        "INSERT INTO stock_count_numbers AS n (organization_id, branch_id, last_number)
         VALUES ($1, $2, 1)
         ON CONFLICT (organization_id, branch_id) DO UPDATE SET last_number = n.last_number + 1
         RETURNING last_number",
    )
    .bind(org.as_uuid())
    .bind(new.site.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let code = reference(&branch_code, number);
    sqlx::query(
        "INSERT INTO stock_counts (id, organization_id, branch_id, number, reference,
             all_locations, all_skus, frozen, note, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(new.id.as_uuid())
    .bind(org.as_uuid())
    .bind(new.site.as_uuid())
    .bind(number)
    .bind(&code)
    .bind(all_locations)
    .bind(all_skus)
    .bind(new.freeze)
    .bind(new.note.as_deref())
    .bind(actor.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(count_db)?;
    sqlx::query(
        "INSERT INTO stock_count_locations (count_id, organization_id, branch_id, location_id)
         SELECT $1, $2, $3, unnest($4::uuid[])",
    )
    .bind(new.id.as_uuid())
    .bind(org.as_uuid())
    .bind(new.site.as_uuid())
    .bind(&locations)
    .execute(&mut *conn)
    .await
    .map_err(count_db)?;
    if let Some(skus) = &skus {
        sqlx::query(
            "INSERT INTO stock_count_skus (count_id, organization_id, sku_id)
             SELECT $1, $2, unnest($3::uuid[])",
        )
        .bind(new.id.as_uuid())
        .bind(org.as_uuid())
        .bind(skus)
        .execute(&mut *conn)
        .await
        .map_err(count_db)?;
    }
    let mut ids = Vec::with_capacity(sheet.len());
    let mut line_locations = Vec::with_capacity(sheet.len());
    let mut line_skus = Vec::with_capacity(sheet.len());
    let mut batches = Vec::with_capacity(sheet.len());
    let mut buckets = Vec::with_capacity(sheet.len());
    for r in &sheet {
        ids.push(StockCountLineId::new().as_uuid());
        line_locations.push(r.try_get::<Uuid, _>("location_id").map_err(db)?);
        line_skus.push(r.try_get::<Uuid, _>("sku_id").map_err(db)?);
        batches.push(r.try_get::<Uuid, _>("batch_id").map_err(db)?);
        buckets.push(r.try_get::<String, _>("bucket_text").map_err(db)?);
    }
    sqlx::query(
        "INSERT INTO stock_count_lines (id, count_id, organization_id, branch_id, line_no,
             location_id, sku_id, batch_id, bucket, on_sheet)
         SELECT s.id, $1, $2, $3, s.n::integer, s.location_id, s.sku_id, s.batch_id,
                s.bucket::stock_bucket, true
         FROM unnest($4::uuid[], $5::uuid[], $6::uuid[], $7::uuid[], $8::text[])
              WITH ORDINALITY AS s (id, location_id, sku_id, batch_id, bucket, n)",
    )
    .bind(new.id.as_uuid())
    .bind(org.as_uuid())
    .bind(new.site.as_uuid())
    .bind(&ids)
    .bind(&line_locations)
    .bind(&line_skus)
    .bind(&batches)
    .bind(&buckets)
    .execute(&mut *conn)
    .await
    .map_err(count_db)?;
    audit(
        conn,
        meta,
        "inventory.count.started",
        new.id,
        None,
        json!({
            "reference": code,
            "site": new.site,
            "all_locations": all_locations,
            "locations": locations.len(),
            "all_skus": all_skus,
            "skus": skus.as_ref().map(Vec::len),
            "freeze": new.freeze,
            "sheet_lines": ids.len(),
        }),
    )
    .await
}

// ---------------------------------------------------------------------------
// Approval
// ---------------------------------------------------------------------------

/// One variance to post.
struct Variance {
    line: StockCountLineId,
    location: Uuid,
    sku: Uuid,
    batch: Option<Uuid>,
    lot: Option<(String, Date, String)>,
    bucket: StockBucket,
    quantity: i64,
    base_unit: String,
}

async fn variances(conn: &mut PgConnection, id: StockCountId) -> AppResult<Vec<Variance>> {
    sqlx::query(
        "SELECT l.id, l.location_id, l.sku_id, COALESCE(l.batch_id, b.id) AS batch_id,
                l.lot_number, l.expires_on, l.expiry_precision::text AS precision_text,
                l.bucket::text AS bucket_text, l.counted_base - l.expected_base AS variance,
                k.base_unit
         FROM stock_count_lines l
         JOIN skus k ON k.id = l.sku_id
         LEFT JOIN batches b ON l.batch_id IS NULL AND b.organization_id = l.organization_id
              AND b.sku_id = l.sku_id AND b.lot_key = batch_lot_key(l.lot_number)
         WHERE l.count_id = $1 AND l.counted_base <> l.expected_base
         ORDER BY l.line_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        let bucket: String = r.try_get("bucket_text").map_err(db)?;
        let lot: Option<String> = r.try_get("lot_number").map_err(db)?;
        let expires: Option<Date> = r.try_get("expires_on").map_err(db)?;
        let precision: Option<String> = r.try_get("precision_text").map_err(db)?;
        Ok(Variance {
            line: StockCountLineId::from_uuid(r.try_get("id").map_err(db)?),
            location: r.try_get("location_id").map_err(db)?,
            sku: r.try_get("sku_id").map_err(db)?,
            batch: r.try_get("batch_id").map_err(db)?,
            lot: match (lot, expires, precision) {
                (Some(l), Some(e), Some(p)) => Some((l, e, p)),
                _ => None,
            },
            bucket: stored(&bucket)?,
            quantity: r.try_get("variance").map_err(db)?,
            base_unit: r.try_get("base_unit").map_err(db)?,
        })
    })
    .collect()
}

/// Refuses an approval whose losses would cut into stock reserved for orders, naming the
/// orders (gate 1 Q7: no automatic unreserving). Takes the stock locks of those SKUs.
async fn check_reserved(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
    lines: &[Variance],
) -> AppResult<()> {
    let taking: BTreeSet<Uuid> = lines
        .iter()
        .filter(|v| v.quantity < 0 && v.bucket == StockBucket::Available)
        .map(|v| v.sku)
        .collect();
    for sku in &taking {
        lock_stock(conn, org, site, SkuId::from_uuid(*sku)).await?;
    }
    let mut short = Vec::new();
    let mut orders = BTreeSet::new();
    for v in lines
        .iter()
        .filter(|v| v.quantity < 0 && v.bucket == StockBucket::Available)
    {
        let Some(batch) = v.batch else { continue };
        let r = sqlx::query(
            "SELECT COALESCE((SELECT quantity FROM stock_balances
                              WHERE organization_id = $1 AND location_id = $2 AND sku_id = $3
                                AND batch_id = $4 AND bucket = 'available'), 0) AS on_hand,
                    balance_reserved($1, $2, $3, $4) AS reserved",
        )
        .bind(org.as_uuid())
        .bind(v.location)
        .bind(v.sku)
        .bind(batch)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
        let on_hand: i64 = r.try_get("on_hand").map_err(db)?;
        let reserved: i64 = r.try_get("reserved").map_err(db)?;
        if on_hand + v.quantity < reserved {
            short.push(v.line);
            let numbers: Vec<i32> = sqlx::query_scalar(
                "SELECT DISTINCT o.number FROM stock_reservations r
                 JOIN sales_orders o ON o.id = r.source_id
                 WHERE r.organization_id = $1 AND r.location_id = $2 AND r.sku_id = $3
                   AND r.batch_id = $4 AND r.status = 'active' AND r.source_kind = 'sales_order'
                 ORDER BY o.number",
            )
            .bind(org.as_uuid())
            .bind(v.location)
            .bind(v.sku)
            .bind(batch)
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?;
            orders.extend(numbers);
        }
    }
    if short.is_empty() {
        return Ok(());
    }
    let line_nos: Vec<i32> = sqlx::query_scalar(
        "SELECT line_no FROM stock_count_lines WHERE id = ANY($1) ORDER BY line_no",
    )
    .bind(short.iter().map(|l| l.as_uuid()).collect::<Vec<_>>())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let orders: Vec<String> = orders.into_iter().map(order_code).collect();
    Err(AppError::Precondition {
        code: "RESERVED_SHORTFALL",
        message: format!(
            "line(s) {} would take stock reserved for {}: release or move those reservations, \
             or recount, before approving",
            line_nos
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            if orders.is_empty() {
                "orders".to_owned()
            } else {
                orders.join(", ")
            }
        ),
    })
}

async fn approve_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    id: StockCountId,
    site: BranchId,
    lines: &[ApprovedLine],
    entry: Option<&EntryDraft>,
) -> AppResult<serde_json::Value> {
    let org = meta.organization_id;
    let actor = user(meta)?;
    let reference: String = sqlx::query_scalar("SELECT reference FROM stock_counts WHERE id = $1")
        .bind(id.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    // Every line's reason and what it posts.
    let reasons: BTreeMap<StockCountLineId, Option<&str>> = lines
        .iter()
        .map(|l| (l.line, l.reason.as_deref()))
        .collect();
    let all: Vec<(Uuid, i64, i32)> = sqlx::query_as(
        "SELECT id, counted_base - expected_base, line_no FROM stock_count_lines
         WHERE count_id = $1 ORDER BY line_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for (line, variance, line_no) in &all {
        let reason = reasons
            .get(&StockCountLineId::from_uuid(*line))
            .copied()
            .flatten();
        if *variance != 0 && reason.is_none() {
            return Err(AppError::field(
                format!("lines.{line_no}.reason"),
                format!("line {line_no}: say why the count differs"),
            ));
        }
        sqlx::query(
            "UPDATE stock_count_lines SET reason = $2, posted_quantity = $3, version = version + 1
             WHERE id = $1",
        )
        .bind(line)
        .bind(reason)
        .bind(variance)
        .execute(&mut *conn)
        .await
        .map_err(count_db)?;
    }

    let variances = variances(conn, id).await?;
    check_reserved(conn, org, site, &variances).await?;
    let mut postings = Vec::new();
    for (chunk, (start, end)) in chunks(variances.len(), MAX_LINES).into_iter().enumerate() {
        let mut posting_lines = Vec::with_capacity(end - start);
        for v in &variances[start..end] {
            let batch = match (v.batch, &v.lot) {
                (Some(b), _) => BatchRef::Id(BatchId::from_uuid(b)),
                (None, Some((lot, expires_on, precision))) => BatchRef::Lot {
                    lot_number: medina_domain::inventory::LotNumber::parse(lot)
                        .map_err(AppError::internal)?,
                    expiry: Expiry {
                        expires_on: *expires_on,
                        precision: stored(precision)?,
                    },
                    manufactured_on: None,
                },
                (None, None) => return Err(AppError::internal("a count line without a batch")),
            };
            posting_lines.push(PostingLine {
                location_id: LocationId::from_uuid(v.location),
                sku_id: SkuId::from_uuid(v.sku),
                batch,
                bucket: v.bucket,
                quantity: v.quantity,
                unit: UnitCode::parse("unit", &v.base_unit).map_err(AppError::internal)?,
            });
        }
        let posted = post_stock(
            conn,
            meta,
            actor,
            &NewPosting {
                site,
                kind: PostingKind::Count,
                source: PostingSource {
                    kind: COUNT_SOURCE.into(),
                    id: Uuid::now_v7(),
                },
                reason: Some(format!("Stock count {reference}")),
                lines: posting_lines,
            },
        )
        .await?;
        sqlx::query(
            "INSERT INTO stock_count_postings (count_id, organization_id, branch_id, chunk_no,
                 posting_id)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .bind(i16::try_from(chunk + 1).map_err(AppError::internal)?)
        .bind(posted.id.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(count_db)?;
        postings.push(posted.id);
    }
    // Found lots are recorded now: the lines name their batches.
    sqlx::query(
        "UPDATE stock_count_lines l SET batch_id = b.id
         FROM batches b
         WHERE l.count_id = $1 AND l.batch_id IS NULL AND b.organization_id = l.organization_id
           AND b.sku_id = l.sku_id AND b.lot_key = batch_lot_key(l.lot_number)",
    )
    .bind(id.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(count_db)?;
    let entry_id = match entry {
        Some(e) => Some(post_entry(conn, meta, e, None).await?),
        None => None,
    };
    sqlx::query(
        "UPDATE stock_counts
         SET status = 'posted', approved_by = $2, approved_at = now(), finance_entry_id = $3,
             updated_at = now(), version = version + 1
         WHERE id = $1",
    )
    .bind(id.as_uuid())
    .bind(actor.as_uuid())
    .bind(entry_id.map(|e| e.as_uuid()))
    .execute(&mut *conn)
    .await
    .map_err(count_db)?;
    Ok(json!({
        "postings": postings,
        "variance_lines": variances.len(),
        "finance_entry_id": entry_id,
    }))
}

impl CountStore for PgDirectory {
    async fn start_count(&self, meta: &CommandMeta, new: &NewCount) -> AppResult<StockCount> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<StockCountId>(&mut tx, meta, START_SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                start_in(&mut tx, meta, new).await?;
                complete(&mut tx, meta, START_SCOPE, &new.id).await?;
                new.id
            }
        };
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(count_db)?;
        Ok(saved)
    }

    async fn get_count(
        &self,
        organization: OrganizationId,
        id: StockCountId,
    ) -> AppResult<Option<StockCount>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id).await
    }

    async fn list_counts(
        &self,
        organization: OrganizationId,
        filter: &CountFilter,
        page: Page,
    ) -> AppResult<Paged<StockCountSummary>> {
        let visible: Vec<Uuid> = filter.visible.iter().map(|b| b.as_uuid()).collect();
        let rows = sqlx::query(
            "SELECT c.id, c.branch_id, br.name AS branch_name, c.reference,
                    c.status::text AS status_text, c.all_locations, c.all_skus,
                    (c.frozen AND c.freeze_lifted_at IS NULL
                     AND c.status IN ('counting', 'submitted')) AS frozen_now,
                    (SELECT count(*) FROM stock_count_locations s WHERE s.count_id = c.id)
                        AS location_count,
                    (SELECT count(*) FROM stock_count_lines l WHERE l.count_id = c.id)
                        AS line_count,
                    (SELECT count(*) FROM stock_count_lines l
                     WHERE l.count_id = c.id AND l.counted_base IS NOT NULL) AS counted_count,
                    u.display_name AS created_by_name, c.created_at, c.submitted_at,
                    c.approved_at, c.cancelled_at, c.version
             FROM stock_counts c
             JOIN branches br ON br.id = c.branch_id
             JOIN users u ON u.id = c.created_by
             WHERE c.organization_id = $1 AND c.branch_id = ANY($2)
               AND ($3::uuid IS NULL OR c.branch_id = $3)
               AND ($4::text IS NULL OR c.status::text = $4)
               AND ($5::uuid IS NULL OR c.id < $5)
             ORDER BY c.id DESC LIMIT $6",
        )
        .bind(organization.as_uuid())
        .bind(&visible)
        .bind(filter.site.map(|s| s.as_uuid()))
        .bind(filter.status.map(|s| s.as_str()))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let more = rows.len() > page.limit as usize;
        let items = rows
            .iter()
            .take(page.limit as usize)
            .map(|r| {
                let status: String = r.try_get("status_text").map_err(db)?;
                Ok(StockCountSummary {
                    id: StockCountId::from_uuid(r.try_get("id").map_err(db)?),
                    branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
                    branch_name: r.try_get("branch_name").map_err(db)?,
                    reference: r.try_get("reference").map_err(db)?,
                    status: stored(&status)?,
                    all_locations: r.try_get("all_locations").map_err(db)?,
                    all_skus: r.try_get("all_skus").map_err(db)?,
                    frozen: r.try_get("frozen_now").map_err(db)?,
                    location_count: r.try_get("location_count").map_err(db)?,
                    line_count: r.try_get("line_count").map_err(db)?,
                    counted_count: r.try_get("counted_count").map_err(db)?,
                    created_by_name: r.try_get("created_by_name").map_err(db)?,
                    created_at: r.try_get("created_at").map_err(db)?,
                    submitted_at: r.try_get("submitted_at").map_err(db)?,
                    approved_at: r.try_get("approved_at").map_err(db)?,
                    cancelled_at: r.try_get("cancelled_at").map_err(db)?,
                    version: r.try_get("version").map_err(db)?,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        let next_cursor = if more {
            items.last().map(|c| c.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn save_count(
        &self,
        meta: &CommandMeta,
        id: StockCountId,
        save: &SaveCount,
    ) -> AppResult<(CountStatus, CountLine)> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let line = match claim::<StockCountLineId>(&mut tx, meta, SAVE_SCOPE).await? {
            Claim::Replay(line) => line,
            Claim::Fresh => {
                let actor = user(meta)?;
                let (_, status, _) = lock(&mut tx, org, id, true).await?;
                if !status.countable() {
                    return Err(wrong_status(status, "counted"));
                }
                let r = sqlx::query(
                    "SELECT sku_id, version FROM stock_count_lines
                     WHERE id = $1 AND count_id = $2 FOR UPDATE",
                )
                .bind(save.line.as_uuid())
                .bind(id.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or(AppError::NotFound("count line"))?;
                check_version(r.try_get("version").map_err(db)?, save.expected_version)?;
                let sku = SkuId::from_uuid(r.try_get("sku_id").map_err(db)?);
                let converted = convert(&mut tx, org, sku, &save.entered).await?;
                let (location, sku, batch, bucket, _) = line_batch(&mut tx, save.line).await?;
                let expected = snapshot(&mut tx, org, (location, sku, batch, bucket)).await?;
                let counted = converted.0;
                record_count(
                    &mut tx, org, id, save.line, actor, converted, expected, true,
                )
                .await?;
                audit(
                    &mut tx,
                    meta,
                    "inventory.count.line_counted",
                    id,
                    None,
                    json!({"line_id": save.line, "counted_base": counted,
                           "expected_base": expected.0}),
                )
                .await?;
                complete(&mut tx, meta, SAVE_SCOPE, &save.line).await?;
                save.line
            }
        };
        let saved = must_line(&mut tx, org, id, line).await?;
        tx.commit().await.map_err(count_db)?;
        Ok(saved)
    }

    async fn add_found(
        &self,
        meta: &CommandMeta,
        id: StockCountId,
        found: &FoundLine,
    ) -> AppResult<(CountStatus, CountLine)> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let line = match claim::<StockCountLineId>(&mut tx, meta, ADD_SCOPE).await? {
            Claim::Replay(line) => line,
            Claim::Fresh => {
                let actor = user(meta)?;
                let (site, status, _) = lock(&mut tx, org, id, false).await?;
                if !status.countable() {
                    return Err(wrong_status(status, "counted"));
                }
                let r = sqlx::query(
                    "SELECT EXISTS (SELECT 1 FROM stock_count_locations
                                    WHERE count_id = $1 AND location_id = $2) AS in_locations,
                            (c.all_skus OR EXISTS (SELECT 1 FROM stock_count_skus
                                                   WHERE count_id = $1 AND sku_id = $3))
                                AS in_skus,
                            EXISTS (SELECT 1 FROM skus WHERE organization_id = $4 AND id = $3)
                                AS sku_exists,
                            (now() AT TIME ZONE br.timezone)::date AS site_today
                     FROM stock_counts c JOIN branches br ON br.id = c.branch_id
                     WHERE c.id = $1",
                )
                .bind(id.as_uuid())
                .bind(found.location.as_uuid())
                .bind(found.sku.as_uuid())
                .bind(org.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                if !r.try_get::<bool, _>("in_locations").map_err(db)? {
                    return Err(AppError::field(
                        "location_id",
                        "not a location of this count",
                    ));
                }
                if !r.try_get::<bool, _>("sku_exists").map_err(db)? {
                    return Err(AppError::field("sku_id", "no such SKU"));
                }
                if !r.try_get::<bool, _>("in_skus").map_err(db)? {
                    return Err(AppError::field("sku_id", "not a SKU this count covers"));
                }
                let today: Date = r.try_get("site_today").map_err(db)?;
                // The batch: recorded, or a lot (the recorded batch when it already exists).
                let (batch, lot, expires_on) = match &found.batch {
                    FoundBatch::Id(b) => {
                        let row = sqlx::query(
                            "SELECT sku_id, expires_on FROM batches
                             WHERE organization_id = $1 AND id = $2",
                        )
                        .bind(org.as_uuid())
                        .bind(b.as_uuid())
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db)?
                        .ok_or_else(|| AppError::field("batch_id", "no such batch"))?;
                        if row.try_get::<Uuid, _>("sku_id").map_err(db)? != found.sku.as_uuid() {
                            return Err(AppError::field("batch_id", "not a batch of this SKU"));
                        }
                        (
                            Some(*b),
                            None,
                            row.try_get::<Date, _>("expires_on").map_err(db)?,
                        )
                    }
                    FoundBatch::Lot { lot_number, expiry } => {
                        let row = sqlx::query(
                            "SELECT id, expires_on, expiry_precision::text AS precision_text
                             FROM batches
                             WHERE organization_id = $1 AND sku_id = $2
                               AND lot_key = batch_lot_key($3)",
                        )
                        .bind(org.as_uuid())
                        .bind(found.sku.as_uuid())
                        .bind(lot_number.as_str())
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db)?;
                        match row {
                            Some(row) => {
                                let on: Date = row.try_get("expires_on").map_err(db)?;
                                let precision: String =
                                    row.try_get("precision_text").map_err(db)?;
                                if on != expiry.expires_on || precision != expiry.precision.as_str()
                                {
                                    return Err(AppError::field(
                                        "expiry",
                                        format!(
                                            "lot {} is recorded with expiry {on}: check the pack",
                                            lot_number.as_str()
                                        ),
                                    ));
                                }
                                (
                                    Some(BatchId::from_uuid(row.try_get("id").map_err(db)?)),
                                    None,
                                    on,
                                )
                            }
                            None => (None, Some((lot_number, *expiry)), expiry.expires_on),
                        }
                    }
                };
                if found.bucket == StockBucket::Available
                    && found.entered.quantity > 0
                    && expires_on <= today
                {
                    return Err(AppError::field(
                        "bucket",
                        "this batch has expired: count it in the expired bucket",
                    ));
                }
                let existing: Option<i32> = sqlx::query_scalar(
                    "SELECT l.line_no FROM stock_count_lines l
                     WHERE l.count_id = $1 AND l.location_id = $2 AND l.sku_id = $3
                       AND l.bucket = $4::stock_bucket
                       AND (l.batch_id = $5
                            OR ($5::uuid IS NULL AND l.batch_id IS NULL
                                AND batch_lot_key(l.lot_number) = batch_lot_key($6)))",
                )
                .bind(id.as_uuid())
                .bind(found.location.as_uuid())
                .bind(found.sku.as_uuid())
                .bind(found.bucket.as_str())
                .bind(batch.map(|b| b.as_uuid()))
                .bind(lot.as_ref().map(|(l, _)| l.as_str()))
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
                if let Some(n) = existing {
                    return Err(line_exists(Some(n)));
                }
                let converted = convert(&mut tx, org, found.sku, &found.entered).await?;
                sqlx::query(
                    "INSERT INTO stock_count_lines (id, count_id, organization_id, branch_id,
                         line_no, location_id, sku_id, batch_id, lot_number, expires_on,
                         expiry_precision, bucket, on_sheet)
                     VALUES ($1, $2, $3, $4,
                             (SELECT COALESCE(max(line_no), 0) + 1 FROM stock_count_lines
                              WHERE count_id = $2),
                             $5, $6, $7, $8, $9, $10::expiry_precision, $11::stock_bucket, false)",
                )
                .bind(found.id.as_uuid())
                .bind(id.as_uuid())
                .bind(org.as_uuid())
                .bind(site.as_uuid())
                .bind(found.location.as_uuid())
                .bind(found.sku.as_uuid())
                .bind(batch.map(|b| b.as_uuid()))
                .bind(lot.as_ref().map(|(l, _)| l.as_str()))
                .bind(lot.as_ref().map(|(_, e)| e.expires_on))
                .bind(lot.as_ref().map(|(_, e)| e.precision.as_str()))
                .bind(found.bucket.as_str())
                .execute(&mut *tx)
                .await
                .map_err(count_db)?;
                let expected = snapshot(
                    &mut tx,
                    org,
                    (
                        found.location.as_uuid(),
                        found.sku.as_uuid(),
                        batch.map(|b| b.as_uuid()),
                        found.bucket,
                    ),
                )
                .await?;
                let counted = converted.0;
                record_count(
                    &mut tx, org, id, found.id, actor, converted, expected, false,
                )
                .await?;
                audit(
                    &mut tx,
                    meta,
                    "inventory.count.line_found",
                    id,
                    None,
                    json!({"line_id": found.id, "location_id": found.location,
                           "sku_id": found.sku, "batch_id": batch,
                           "lot_number": lot.as_ref().map(|(l, _)| l.as_str()),
                           "bucket": found.bucket, "counted_base": counted}),
                )
                .await?;
                complete(&mut tx, meta, ADD_SCOPE, &found.id).await?;
                found.id
            }
        };
        let saved = must_line(&mut tx, org, id, line).await?;
        tx.commit().await.map_err(count_db)?;
        Ok(saved)
    }

    async fn step_count(
        &self,
        meta: &CommandMeta,
        id: StockCountId,
        expected_version: i32,
        command: CountCommand<'_>,
    ) -> AppResult<StockCount> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let mut posted = false;
        if let Claim::Fresh = claim::<StockCountId>(&mut tx, meta, STEP_SCOPE).await? {
            let actor = user(meta)?;
            let (site, status, version) = lock(&mut tx, org, id, false).await?;
            check_version(version, expected_version)?;
            match command {
                CountCommand::Submit => {
                    if status != CountStatus::Counting {
                        return Err(wrong_status(status, "submitted"));
                    }
                    let open: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM stock_count_lines
                         WHERE count_id = $1 AND counted_base IS NULL",
                    )
                    .bind(id.as_uuid())
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db)?;
                    if open > 0 {
                        return Err(AppError::Precondition {
                            code: "COUNT_INCOMPLETE",
                            message: format!(
                                "{open} line(s) have no count yet: count them, or enter 0 \
                                 when none is found"
                            ),
                        });
                    }
                    sqlx::query(
                        "UPDATE stock_counts
                         SET status = 'submitted', submitted_by = $2, submitted_at = now(),
                             updated_at = now(), version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(actor.as_uuid())
                    .execute(&mut *tx)
                    .await
                    .map_err(count_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "inventory.count.submitted",
                        id,
                        None,
                        json!({}),
                    )
                    .await?;
                }
                CountCommand::Recount { lines } => {
                    if status != CountStatus::Submitted {
                        return Err(wrong_status(status, "sent back for a recount"));
                    }
                    let ids: Vec<Uuid> = lines.iter().map(|l| l.as_uuid()).collect();
                    let known: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM stock_count_lines WHERE count_id = $1 AND id = ANY($2)",
                    )
                    .bind(id.as_uuid())
                    .bind(&ids)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db)?;
                    if known != i64::try_from(ids.len()).map_err(AppError::internal)? {
                        return Err(AppError::field("line_ids", "not all lines of this count"));
                    }
                    sqlx::query(
                        "UPDATE stock_counts
                         SET status = 'counting', updated_at = now(), version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .execute(&mut *tx)
                    .await
                    .map_err(count_db)?;
                    sqlx::query(
                        "UPDATE stock_count_lines
                         SET round = round + 1, counted_base = NULL, entered_quantity = NULL,
                             entered_unit = NULL, sku_uom_id = NULL, expected_base = NULL,
                             balance_posting_id = NULL, counted_by = NULL, counted_at = NULL,
                             version = version + 1
                         WHERE count_id = $1 AND id = ANY($2)",
                    )
                    .bind(id.as_uuid())
                    .bind(&ids)
                    .execute(&mut *tx)
                    .await
                    .map_err(count_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "inventory.count.recount",
                        id,
                        None,
                        json!({"line_ids": ids}),
                    )
                    .await?;
                }
                CountCommand::Approve { lines, entry } => {
                    if status != CountStatus::Submitted {
                        return Err(wrong_status(status, "approved"));
                    }
                    let changes = approve_in(&mut tx, meta, id, site, lines, entry).await?;
                    audit(&mut tx, meta, "inventory.count.approved", id, None, changes).await?;
                    posted = true;
                }
                CountCommand::Cancel { reason } => {
                    if !status.open() {
                        return Err(wrong_status(status, "cancelled"));
                    }
                    sqlx::query(
                        "UPDATE stock_counts
                         SET status = 'cancelled', cancelled_by = $2, cancelled_at = now(),
                             cancel_reason = $3, updated_at = now(), version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(actor.as_uuid())
                    .bind(reason)
                    .execute(&mut *tx)
                    .await
                    .map_err(count_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "inventory.count.cancelled",
                        id,
                        Some(reason),
                        json!({}),
                    )
                    .await?;
                }
                CountCommand::LiftFreeze { reason } => {
                    if !status.open() {
                        return Err(wrong_status(status, "unfrozen"));
                    }
                    let updated = sqlx::query(
                        "UPDATE stock_counts
                         SET freeze_lifted_by = $2, freeze_lifted_at = now(),
                             freeze_lift_reason = $3, updated_at = now(), version = version + 1
                         WHERE id = $1 AND frozen AND freeze_lifted_at IS NULL",
                    )
                    .bind(id.as_uuid())
                    .bind(actor.as_uuid())
                    .bind(reason)
                    .execute(&mut *tx)
                    .await
                    .map_err(count_db)?
                    .rows_affected();
                    if updated == 0 {
                        return Err(AppError::InvalidState(
                            "this count does not freeze its stock (or the freeze is lifted)".into(),
                        ));
                    }
                    audit(
                        &mut tx,
                        meta,
                        "inventory.count.freeze_lifted",
                        id,
                        Some(reason),
                        json!({}),
                    )
                    .await?;
                }
            }
            complete(&mut tx, meta, STEP_SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        if posted {
            commit_ledger(tx).await?;
        } else {
            tx.commit().await.map_err(count_db)?;
        }
        Ok(saved)
    }
}

/// The open, frozen count holding each of these location + SKU pairs, if any: the posting
/// path refuses them before writing (`STOCK_FROZEN`); the database trigger is the last word.
pub(crate) async fn check_frozen(
    conn: &mut PgConnection,
    org: OrganizationId,
    kind: PostingKind,
    pairs: &BTreeSet<(LocationId, SkuId)>,
) -> AppResult<()> {
    if kind == PostingKind::Count || pairs.is_empty() {
        return Ok(());
    }
    let (locations, skus): (Vec<Uuid>, Vec<Uuid>) = pairs
        .iter()
        .map(|(l, s)| (l.as_uuid(), s.as_uuid()))
        .unzip();
    let held: Option<String> = sqlx::query_scalar(
        "SELECT stock_count_frozen($1, p.location_id, p.sku_id)
         FROM unnest($2::uuid[], $3::uuid[]) AS p (location_id, sku_id)
         WHERE stock_count_frozen($1, p.location_id, p.sku_id) IS NOT NULL
         LIMIT 1",
    )
    .bind(org.as_uuid())
    .bind(&locations)
    .bind(&skus)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    match held {
        Some(r) => Err(frozen(&format!("stock frozen by count {r}"))),
        None => Ok(()),
    }
}
