//! Stock transfer store (ADR 0014; plan `branch-pricing` phase 3).
//!
//! Each command is one transaction: claim the idempotency key, lock the transfer, check its
//! version and status, write, audit, store the result. Dispatch, receipt and resolution post
//! to the stock ledger through the one posting service ([`post_in`]) and commit with
//! [`commit_ledger`]:
//!
//! - dispatch (`transfer_dispatch`, at the sender): available stock leaves the picked
//!   locations for the sender's transit location; the transfer prices are fixed;
//! - receipt: a `transit_release` at the sender takes what arrived out of transit and a
//!   `transfer_receipt` at the branch adds it, available or damaged; the branch's own
//!   moving-average cost of each SKU moves by the transfer unit cost;
//! - resolution of a short quantity: found (release plus receipt, as on receipt) or lost (a
//!   release alone, with the reason).
//!
//! Every ledger quantity is in base units: picks of one batch on two lines share balance keys.

use std::collections::BTreeMap;

use medina_application::context::CommandMeta;
use medina_application::error::FieldError;
use medina_application::inventory::{line_factor, validate};
use medina_application::ports::catalogue::ApprovedUnit;
use medina_application::ports::inventory::{
    BatchRef, NewPosting, Posting, PostingLine, PostingSource,
};
use medina_application::ports::transfers::{
    BranchCost, DispatchInput, NewTransfer, NewTransferLine, PricingInForce, ReceiveInput,
    ResolveInput, Transfer, TransferFilter, TransferLine, TransferPatch, TransferPick,
    TransferResolution, TransferStepInput, TransferStore, TransferSummary,
};
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::costing::CostingError;
use medina_domain::inventory::transfers::{
    self as rules, ResolutionKind, TransferStatus, TransferStep,
};
use medina_domain::inventory::{ExpiryPrecision, PostingKind, StockBucket};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BatchId, BranchCostChangeId, BranchId, LocationId, OrganizationId, PostingId,
    SettingProposalId, SkuId, SkuUomId, TransferId, TransferResolutionId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::catalogue::approved_uom;
use super::inventory::{commit_ledger, post_in};
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db,
};

/// Ledger source kinds: each document posts once per kind.
pub const DISPATCH_SOURCE: &str = "transfer_dispatch";
pub const RELEASE_SOURCE: &str = "transfer_release";
pub const RECEIPT_SOURCE: &str = "transfer_receipt";
pub const RESOLUTION_SOURCE: &str = "transfer_resolution";
pub const RESOLUTION_RECEIPT_SOURCE: &str = "transfer_resolution_receipt";

const TRANSFER_COLUMNS: &str = "id, number, from_branch_id, to_branch_id, status::text AS status, \
     note, version, created_by, created_at, updated_by, updated_at, submitted_by, submitted_at, \
     decided_by, decided_at, decision_comment, cancelled_by, cancelled_at, cancel_reason, \
     dispatched_by, dispatched_at, dispatch_posting_id, settings_proposal_id, received_by, \
     received_at, receiving_location_id, release_posting_id, receipt_posting_id";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("transfers are made by a signed-in person".into()))
}

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse()
        .map_err(|e| AppError::internal(format!("stored transfer data is invalid: {e}")))
}

fn decimal(text: &str) -> AppResult<Decimal> {
    Decimal::from_str_exact(text).map_err(AppError::internal)
}

fn opt_decimal(row: &PgRow, column: &str) -> AppResult<Option<Decimal>> {
    let text: Option<String> = row.try_get(column).map_err(db)?;
    text.as_deref().map(decimal).transpose()
}

fn costing_error(e: CostingError) -> AppError {
    AppError::internal(format!("branch cost: {e}"))
}

fn pick_field(i: usize, field: &str, message: impl Into<String>) -> AppError {
    AppError::field(format!("picks[{i}].{field}"), message)
}

/// Errors the database raises for transfer rules, as callers should see them.
fn transfer_error(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, name)) if name == "transfers_four_eyes" => AppError::Forbidden(
            "SELF_APPROVAL: you drafted or submitted this transfer; someone else decides it".into(),
        ),
        Some((_, name)) if name == "transfer_lines_one_per_unit" => AppError::field(
            "lines",
            "repeats a SKU and unit: add the quantities on one line",
        ),
        _ => db(e),
    }
}

fn uid(row: &PgRow, column: &str) -> AppResult<Uuid> {
    row.try_get(column).map_err(db)
}

fn opt_uid(row: &PgRow, column: &str) -> AppResult<Option<Uuid>> {
    row.try_get(column).map_err(db)
}

fn transfer_row(row: &PgRow) -> AppResult<Transfer> {
    let status: String = row.try_get("status").map_err(db)?;
    let user = |c: &str| opt_uid(row, c).map(|u| u.map(UserId::from_uuid));
    let posting = |c: &str| opt_uid(row, c).map(|u| u.map(PostingId::from_uuid));
    Ok(Transfer {
        id: TransferId::from_uuid(uid(row, "id")?),
        number: row.try_get("number").map_err(db)?,
        from_branch: BranchId::from_uuid(uid(row, "from_branch_id")?),
        to_branch: BranchId::from_uuid(uid(row, "to_branch_id")?),
        status: stored(&status)?,
        note: row.try_get("note").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
        created_by: UserId::from_uuid(uid(row, "created_by")?),
        created_at: row.try_get("created_at").map_err(db)?,
        updated_by: UserId::from_uuid(uid(row, "updated_by")?),
        updated_at: row.try_get("updated_at").map_err(db)?,
        submitted_by: user("submitted_by")?,
        submitted_at: row.try_get("submitted_at").map_err(db)?,
        decided_by: user("decided_by")?,
        decided_at: row.try_get("decided_at").map_err(db)?,
        decision_comment: row.try_get("decision_comment").map_err(db)?,
        cancelled_by: user("cancelled_by")?,
        cancelled_at: row.try_get("cancelled_at").map_err(db)?,
        cancel_reason: row.try_get("cancel_reason").map_err(db)?,
        dispatched_by: user("dispatched_by")?,
        dispatched_at: row.try_get("dispatched_at").map_err(db)?,
        dispatch_posting_id: posting("dispatch_posting_id")?,
        settings_proposal_id: opt_uid(row, "settings_proposal_id")?
            .map(SettingProposalId::from_uuid),
        received_by: user("received_by")?,
        received_at: row.try_get("received_at").map_err(db)?,
        receiving_location_id: opt_uid(row, "receiving_location_id")?.map(LocationId::from_uuid),
        release_posting_id: posting("release_posting_id")?,
        receipt_posting_id: posting("receipt_posting_id")?,
        lines: Vec::new(),
        resolutions: Vec::new(),
    })
}

/// A transfer with its lines, picks and resolutions; `lock` takes the row lock.
async fn load_transfer(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: TransferId,
    lock: bool,
) -> AppResult<Option<Transfer>> {
    let row = sqlx::query(AssertSqlSafe(format!(
        "SELECT {TRANSFER_COLUMNS} FROM transfers WHERE organization_id = $1 AND id = $2{}",
        if lock { " FOR UPDATE" } else { "" }
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    let Some(row) = row else { return Ok(None) };
    let mut t = transfer_row(&row)?;

    let picks = sqlx::query(
        "SELECT p.line_no, p.pick_no, p.batch_id, b.lot_number, b.expires_on,
                b.expiry_precision::text AS expiry_precision, p.from_location_id, p.quantity,
                p.received_quantity, p.damaged_quantity, p.found_quantity, p.lost_quantity
         FROM transfer_picks p JOIN batches b ON b.id = p.batch_id
         WHERE p.transfer_id = $1 ORDER BY p.line_no, p.pick_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut by_line: BTreeMap<i32, Vec<TransferPick>> = BTreeMap::new();
    for r in &picks {
        let precision: String = r.try_get("expiry_precision").map_err(db)?;
        by_line
            .entry(r.try_get("line_no").map_err(db)?)
            .or_default()
            .push(TransferPick {
                pick_no: r.try_get("pick_no").map_err(db)?,
                batch_id: BatchId::from_uuid(uid(r, "batch_id")?),
                lot_number: r.try_get("lot_number").map_err(db)?,
                expires_on: r.try_get("expires_on").map_err(db)?,
                expiry_precision: stored::<ExpiryPrecision>(&precision)?,
                from_location_id: LocationId::from_uuid(uid(r, "from_location_id")?),
                quantity: r.try_get("quantity").map_err(db)?,
                received_quantity: r.try_get("received_quantity").map_err(db)?,
                damaged_quantity: r.try_get("damaged_quantity").map_err(db)?,
                found_quantity: r.try_get("found_quantity").map_err(db)?,
                lost_quantity: r.try_get("lost_quantity").map_err(db)?,
            });
    }

    let lines = sqlx::query(
        "SELECT line_no, sku_id, unit_code, sku_uom_id, base_quantity, quantity,
                average_cost::text AS average_cost,
                transfer_unit_cost::text AS transfer_unit_cost,
                transfer_price::text AS transfer_price
         FROM transfer_lines WHERE transfer_id = $1 ORDER BY line_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for r in &lines {
        let line_no: i32 = r.try_get("line_no").map_err(db)?;
        t.lines.push(TransferLine {
            line_no,
            sku_id: SkuId::from_uuid(uid(r, "sku_id")?),
            unit_code: r.try_get("unit_code").map_err(db)?,
            sku_uom_id: opt_uid(r, "sku_uom_id")?.map(SkuUomId::from_uuid),
            base_quantity: r.try_get("base_quantity").map_err(db)?,
            quantity: r.try_get("quantity").map_err(db)?,
            average_cost: opt_decimal(r, "average_cost")?,
            transfer_unit_cost: opt_decimal(r, "transfer_unit_cost")?,
            transfer_price: opt_decimal(r, "transfer_price")?,
            picks: by_line.remove(&line_no).unwrap_or_default(),
        });
    }

    let resolutions = sqlx::query(
        "SELECT id, line_no, pick_no, kind::text AS kind, quantity, reason, sender_posting_id,
                receipt_posting_id, resolved_by, resolved_at
         FROM transfer_resolutions WHERE transfer_id = $1 ORDER BY resolved_at, id",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for r in &resolutions {
        let kind: String = r.try_get("kind").map_err(db)?;
        t.resolutions.push(TransferResolution {
            id: TransferResolutionId::from_uuid(uid(r, "id")?),
            line_no: r.try_get("line_no").map_err(db)?,
            pick_no: r.try_get("pick_no").map_err(db)?,
            kind: stored(&kind)?,
            quantity: r.try_get("quantity").map_err(db)?,
            reason: r.try_get("reason").map_err(db)?,
            sender_posting_id: PostingId::from_uuid(uid(r, "sender_posting_id")?),
            receipt_posting_id: opt_uid(r, "receipt_posting_id")?.map(PostingId::from_uuid),
            resolved_by: UserId::from_uuid(uid(r, "resolved_by")?),
            resolved_at: r.try_get("resolved_at").map_err(db)?,
        });
    }
    Ok(Some(t))
}

async fn reload(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: TransferId,
) -> AppResult<Transfer> {
    load_transfer(conn, org, id, false)
        .await?
        .ok_or_else(|| AppError::internal("a transfer vanished"))
}

fn audit_view(t: &Transfer) -> serde_json::Value {
    json!({
        "number": t.number, "from_branch_id": t.from_branch, "to_branch_id": t.to_branch,
        "status": t.status, "note": t.note, "version": t.version,
        "lines": t.lines.iter().map(|l| json!({
            "line_no": l.line_no, "sku_id": l.sku_id, "unit_code": l.unit_code,
            "quantity": l.quantity, "base_quantity": l.base_quantity,
        })).collect::<Vec<_>>(),
    })
}

/// A SKU's base unit, refusing one that is missing or not approved.
async fn sku_base_unit(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
) -> AppResult<Option<(String, String)>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT status::text, base_unit FROM skus WHERE organization_id = $1 AND id = $2",
    )
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    Ok(row)
}

/// Replaces a draft's lines, converting each to base units with the SKU's approved unit.
async fn write_lines(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: TransferId,
    lines: &[NewTransferLine],
) -> AppResult<()> {
    let mut rows = Vec::with_capacity(lines.len());
    let mut errors = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let unit = match UnitCode::parse("unit_code", l.unit_code.trim()) {
            Ok(u) => u,
            Err(e) => {
                errors.push(FieldError {
                    field: format!("lines[{i}].unit_code"),
                    message: e.to_string(),
                });
                continue;
            }
        };
        let Some((status, base_unit)) = sku_base_unit(&mut *conn, org, l.sku).await? else {
            errors.push(FieldError {
                field: format!("lines[{i}].sku_id"),
                message: "no such SKU".into(),
            });
            continue;
        };
        if status != "approved" {
            errors.push(FieldError {
                field: format!("lines[{i}].sku_id"),
                message: "the SKU is not approved".into(),
            });
            continue;
        }
        let uom = approved_uom(&mut *conn, org, l.sku, unit.as_str()).await?;
        let approved = uom.map(|uom| ApprovedUnit {
            base_unit: base_unit.clone(),
            uom,
        });
        let entered = u64::try_from(l.quantity).unwrap_or(0);
        match line_factor(
            i,
            PostingKind::TransferDispatch,
            &base_unit,
            unit.as_str(),
            approved.as_ref(),
            entered,
        ) {
            Ok(f) => rows.push((i, l, unit, f)),
            // The ledger names the unit `unit`; a transfer line calls it `unit_code`.
            Err(AppError::Validation(fields)) => {
                errors.extend(fields.into_iter().map(|f| FieldError {
                    field: unit_field(f.field),
                    message: f.message,
                }));
            }
            Err(AppError::InvalidValue { field, message, .. }) => errors.push(FieldError {
                field: unit_field(field),
                message,
            }),
            Err(e) => return Err(e),
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    sqlx::query("DELETE FROM transfer_lines WHERE transfer_id = $1")
        .bind(id.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(transfer_error)?;
    for (i, l, unit, f) in rows {
        sqlx::query(
            "INSERT INTO transfer_lines (transfer_id, organization_id, line_no, sku_id,
                 unit_code, sku_uom_id, base_quantity, quantity)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(i32::try_from(i + 1).map_err(AppError::internal)?)
        .bind(l.sku.as_uuid())
        .bind(unit.as_str())
        .bind(f.sku_uom_id.map(|u| u.as_uuid()))
        .bind(i64::try_from(f.base_quantity).map_err(AppError::internal)?)
        .bind(l.quantity)
        .execute(&mut *conn)
        .await
        .map_err(transfer_error)?;
    }
    Ok(())
}

fn unit_field(field: String) -> String {
    match field.strip_suffix(".unit") {
        Some(line) => format!("{line}.unit_code"),
        None => field,
    }
}

/// Base units per one of the line's units.
fn per_unit(line: &TransferLine) -> AppResult<i64> {
    if line.quantity <= 0 || line.base_quantity % line.quantity != 0 {
        return Err(AppError::internal(format!(
            "line {}: {} base units for {} {} is not a whole number per unit",
            line.line_no, line.base_quantity, line.quantity, line.unit_code
        )));
    }
    Ok(line.base_quantity / line.quantity)
}

fn unit_code(text: &str) -> AppResult<UnitCode> {
    UnitCode::parse("unit_code", text).map_err(AppError::internal)
}

async fn find_transit(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
) -> AppResult<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT id FROM locations
         WHERE organization_id = $1 AND branch_id = $2 AND location_type = 'transit'",
    )
    .bind(org.as_uuid())
    .bind(site.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)
}

/// The site's transit location, made on first use (`{BRANCH}.TRANSIT`).
pub(super) async fn transit_location(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
) -> AppResult<LocationId> {
    if let Some(id) = find_transit(&mut *conn, org, site).await? {
        return Ok(LocationId::from_uuid(id));
    }
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
         SELECT $1, $2, b.id, upper(b.code) || '.TRANSIT', 'In transit', 'transit'
         FROM branches b WHERE b.organization_id = $2 AND b.id = $3
         ON CONFLICT DO NOTHING",
    )
    .bind(LocationId::new().as_uuid())
    .bind(org.as_uuid())
    .bind(site.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    find_transit(&mut *conn, org, site)
        .await?
        .map(LocationId::from_uuid)
        .ok_or_else(|| {
            AppError::internal("the site has no transit location and one could not be made")
        })
}

async fn batch_expired(conn: &mut PgConnection, batch: BatchId, site: BranchId) -> AppResult<bool> {
    let expired: Option<bool> = sqlx::query_scalar("SELECT batch_expired($1, $2)")
        .bind(batch.as_uuid())
        .bind(site.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    Ok(expired != Some(false))
}

/// Posts at one site in base units; lines keyed by (location, SKU, batch, bucket).
#[allow(clippy::too_many_arguments)]
pub(super) async fn post(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    site: BranchId,
    kind: PostingKind,
    source: (&str, Uuid),
    reason: Option<&str>,
    entries: &BTreeMap<(LocationId, SkuId, BatchId, StockBucket), i64>,
    base_units: &BTreeMap<SkuId, String>,
) -> AppResult<Posting> {
    let mut lines = Vec::with_capacity(entries.len());
    for ((location, sku, batch, bucket), quantity) in entries {
        if *quantity == 0 {
            continue;
        }
        let unit = base_units
            .get(sku)
            .ok_or_else(|| AppError::internal("a SKU's base unit was not read"))?;
        lines.push(PostingLine {
            location_id: *location,
            sku_id: *sku,
            batch: BatchRef::Id(*batch),
            bucket: *bucket,
            quantity: *quantity,
            unit: unit_code(unit)?,
        });
    }
    let posting = NewPosting {
        site,
        kind,
        source: PostingSource {
            kind: source.0.into(),
            id: source.1,
        },
        reason: reason.map(str::to_owned),
        lines,
    };
    validate(&posting)?;
    post_in(&mut *conn, meta, user, &posting).await
}

async fn base_units(
    conn: &mut PgConnection,
    org: OrganizationId,
    t: &Transfer,
) -> AppResult<BTreeMap<SkuId, String>> {
    let skus: Vec<Uuid> = t.lines.iter().map(|l| l.sku_id.as_uuid()).collect();
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, base_unit FROM skus WHERE organization_id = $1 AND id = ANY($2)",
    )
    .bind(org.as_uuid())
    .bind(&skus)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .map(|(id, unit)| (SkuId::from_uuid(id), unit))
        .collect())
}

/// What `quantity` base units of `sku` at `unit_cost` each does to the branch's own average:
/// read and locked before the receipt posts (its on-hand excludes the arriving stock).
struct CostMove {
    sku: SkuId,
    on_hand_before: i64,
    average_before: Option<Decimal>,
    quantity: i64,
    unit_cost: Decimal,
}

/// Locks the branch's cost of these SKUs (in SKU order) and reads where each stands.
async fn cost_moves(
    conn: &mut PgConnection,
    org: OrganizationId,
    branch: BranchId,
    arriving: &BTreeMap<SkuId, (i64, Decimal)>,
    pricing: &PricingInForce,
) -> AppResult<Vec<CostMove>> {
    let mut out = Vec::with_capacity(arriving.len());
    for (sku, (quantity, unit_cost)) in arriving {
        if *quantity <= 0 {
            continue;
        }
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("branch_sku_cost:{org}:{branch}:{sku}"))
            .execute(&mut *conn)
            .await
            .map_err(db)?;
        let on_hand_before: i64 = sqlx::query_scalar(
            "SELECT COALESCE(sum(b.quantity), 0)::bigint FROM stock_balances b
             JOIN locations l ON l.id = b.location_id
             WHERE b.organization_id = $1 AND l.branch_id = $2 AND b.sku_id = $3
               AND l.location_type <> 'transit'",
        )
        .bind(org.as_uuid())
        .bind(branch.as_uuid())
        .bind(sku.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
        let own: Option<String> = sqlx::query_scalar(
            "SELECT average_cost::text FROM branch_sku_costs
             WHERE organization_id = $1 AND branch_id = $2 AND sku_id = $3",
        )
        .bind(org.as_uuid())
        .bind(branch.as_uuid())
        .bind(sku.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
        let average_before = match own {
            Some(text) => Some(decimal(&text)?),
            // Stock the branch held before its first transfer is valued as the organization
            // average plus the transfer markup (BD-20).
            None => {
                let org_average: Option<String> = sqlx::query_scalar(
                    "SELECT average_cost::text FROM sku_costs
                     WHERE organization_id = $1 AND sku_id = $2",
                )
                .bind(org.as_uuid())
                .bind(sku.as_uuid())
                .fetch_optional(&mut *conn)
                .await
                .map_err(db)?
                .flatten();
                rules::default_branch_cost(
                    org_average.as_deref().map(decimal).transpose()?,
                    &pricing.settings,
                )
            }
        };
        out.push(CostMove {
            sku: *sku,
            on_hand_before,
            average_before,
            quantity: *quantity,
            unit_cost: *unit_cost,
        });
    }
    Ok(out)
}

/// Writes the moves read by [`cost_moves`] once the receipt has posted.
async fn apply_cost_moves(
    conn: &mut PgConnection,
    org: OrganizationId,
    branch: BranchId,
    transfer: TransferId,
    posting: PostingId,
    user: UserId,
    moves: &[CostMove],
) -> AppResult<Vec<serde_json::Value>> {
    let mut audit = Vec::with_capacity(moves.len());
    for m in moves {
        let after = rules::branch_average_after(
            m.on_hand_before,
            m.average_before,
            m.quantity,
            m.unit_cost,
        )
        .map_err(costing_error)?;
        sqlx::query(
            "INSERT INTO branch_sku_costs (organization_id, branch_id, sku_id, average_cost,
                 last_unit_cost, last_transfer_id)
             VALUES ($1, $2, $3, $4::numeric, $5::numeric, $6)
             ON CONFLICT (organization_id, branch_id, sku_id) DO UPDATE SET
                 average_cost = EXCLUDED.average_cost,
                 last_unit_cost = EXCLUDED.last_unit_cost,
                 last_transfer_id = EXCLUDED.last_transfer_id,
                 version = branch_sku_costs.version + 1, updated_at = now()",
        )
        .bind(org.as_uuid())
        .bind(branch.as_uuid())
        .bind(m.sku.as_uuid())
        .bind(after.to_string())
        .bind(m.unit_cost.to_string())
        .bind(transfer.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
        sqlx::query(
            "INSERT INTO branch_sku_cost_changes (id, organization_id, branch_id, sku_id,
                 transfer_id, posting_id, on_hand_before, quantity, unit_cost, average_before,
                 average_after, changed_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::numeric, $10::numeric, $11::numeric, $12)",
        )
        .bind(BranchCostChangeId::new().as_uuid())
        .bind(org.as_uuid())
        .bind(branch.as_uuid())
        .bind(m.sku.as_uuid())
        .bind(transfer.as_uuid())
        .bind(posting.as_uuid())
        .bind(m.on_hand_before)
        .bind(m.quantity)
        .bind(m.unit_cost.to_string())
        .bind(m.average_before.map(|a| a.to_string()))
        .bind(after.to_string())
        .bind(user.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
        audit.push(json!({
            "sku_id": m.sku, "on_hand_before": m.on_hand_before, "quantity": m.quantity,
            "unit_cost": m.unit_cost.to_string(),
            "average_before": m.average_before.map(|a| a.to_string()),
            "average_after": after.to_string(),
        }));
    }
    Ok(audit)
}

/// A live location of the branch outside transit: the one asked for, else its first.
async fn receiving_location(
    conn: &mut PgConnection,
    org: OrganizationId,
    branch: BranchId,
    asked: Option<LocationId>,
) -> AppResult<LocationId> {
    if let Some(location) = asked {
        let row: Option<(Uuid, String, bool)> = sqlx::query_as(
            "SELECT branch_id, location_type::text, active FROM locations
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(location.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
        return match row {
            Some((b, kind, true))
                if b == branch.as_uuid() && kind != "transit" && kind != "dispatch" =>
            {
                Ok(location)
            }
            Some((b, _, _)) if b != branch.as_uuid() => Err(AppError::field(
                "location_id",
                "not a location of the receiving branch",
            )),
            Some((_, kind, _)) if kind == "transit" || kind == "dispatch" => Err(AppError::field(
                "location_id",
                "stock is received at a store location",
            )),
            Some(_) => Err(AppError::field("location_id", "the location is inactive")),
            None => Err(AppError::field("location_id", "no such location")),
        };
    }
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM locations
         WHERE organization_id = $1 AND branch_id = $2 AND active
           AND location_type NOT IN ('transit', 'dispatch')
         ORDER BY (location_type = 'store') DESC, code LIMIT 1",
    )
    .bind(org.as_uuid())
    .bind(branch.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    found
        .map(LocationId::from_uuid)
        .ok_or_else(|| AppError::Precondition {
            code: "NO_RECEIVING_LOCATION",
            message: "the branch has no active location to receive into".into(),
        })
}

fn not_in(t: &Transfer, wanted: TransferStatus, doing: &str) -> AppResult<()> {
    if t.status == wanted {
        Ok(())
    } else {
        Err(AppError::InvalidState(format!(
            "transfer TR-{:05} is {}; only a {} transfer can be {doing}",
            t.number, t.status, wanted
        )))
    }
}

impl TransferStore for PgDirectory {
    async fn create_transfer(&self, meta: &CommandMeta, new: &NewTransfer) -> AppResult<Transfer> {
        const SCOPE: &str = "transfers.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(t) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(t);
        }
        let number: i32 = sqlx::query_scalar(
            "INSERT INTO transfer_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = transfer_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = TransferId::new();
        sqlx::query(
            "INSERT INTO transfers (id, organization_id, number, from_branch_id, to_branch_id,
                 note, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $7)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(number)
        .bind(new.from.as_uuid())
        .bind(new.to.as_uuid())
        .bind(new.note.as_deref())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(transfer_error)?;
        write_lines(&mut tx, org, id, &new.lines).await?;
        let t = reload(&mut tx, org, id).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "transfers.transfer.created",
                object_type: "transfer",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"after": audit_view(&t)}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &t).await?;
        tx.commit().await.map_err(db)?;
        Ok(t)
    }

    async fn update_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        patch: &TransferPatch,
    ) -> AppResult<Transfer> {
        const SCOPE: &str = "transfers.update";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(t) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(t);
        }
        let before = load_transfer(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("transfer"))?;
        check_version(before.version, patch.expected_version)?;
        not_in(&before, TransferStatus::Draft, "changed")?;
        if let Some(lines) = &patch.lines {
            write_lines(&mut tx, org, id, lines).await?;
        }
        sqlx::query(
            "UPDATE transfers SET note = CASE WHEN $3 THEN $4 ELSE note END,
                 version = version + 1, updated_by = $5, updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(patch.note.is_some())
        .bind(patch.note.clone().flatten())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(transfer_error)?;
        let after = reload(&mut tx, org, id).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "transfers.transfer.updated",
                object_type: "transfer",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"before": audit_view(&before), "after": audit_view(&after)}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn step_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        step: &TransferStepInput,
    ) -> AppResult<Transfer> {
        const SCOPE: &str = "transfers.step";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(t) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(t);
        }
        let before = load_transfer(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("transfer"))?;
        check_version(before.version, step.expected_version)?;
        let Some(next) = before.status.after(step.step) else {
            return Err(AppError::InvalidState(format!(
                "transfer TR-{:05} is {}; it cannot be {}",
                before.number,
                before.status,
                match step.step {
                    TransferStep::Submit => "submitted",
                    TransferStep::Approve => "approved",
                    TransferStep::Reject => "rejected",
                    TransferStep::Cancel => "cancelled",
                }
            )));
        };
        if step.step.is_decision() && before.is_maker(user) {
            return Err(AppError::Forbidden(
                "SELF_APPROVAL: you drafted, edited or submitted this transfer; someone else \
                 decides it"
                    .into(),
            ));
        }
        let sql = match step.step {
            TransferStep::Submit => {
                "UPDATE transfers SET status = 'submitted', submitted_by = $3,
                     submitted_at = now(), updated_by = $3, updated_at = now(),
                     version = version + 1
                 WHERE organization_id = $1 AND id = $2 AND $4::text IS NULL"
            }
            TransferStep::Approve => {
                "UPDATE transfers SET status = 'approved', decided_by = $3, decided_at = now(),
                     decision_comment = $4, updated_at = now(), version = version + 1
                 WHERE organization_id = $1 AND id = $2"
            }
            TransferStep::Reject => {
                "UPDATE transfers SET status = 'rejected', decided_by = $3, decided_at = now(),
                     decision_comment = $4, updated_at = now(), version = version + 1
                 WHERE organization_id = $1 AND id = $2"
            }
            TransferStep::Cancel => {
                "UPDATE transfers SET status = 'cancelled', cancelled_by = $3,
                     cancelled_at = now(), cancel_reason = $4, updated_at = now(),
                     version = version + 1
                 WHERE organization_id = $1 AND id = $2"
            }
        };
        // A submission carries no comment: bind none so the statement shape stays one.
        let comment = match step.step {
            TransferStep::Submit => None,
            _ => step.comment.as_deref(),
        };
        let updated = sqlx::query(sql)
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(user.as_uuid())
            .bind(comment)
            .execute(&mut *tx)
            .await
            .map_err(transfer_error)?
            .rows_affected();
        if updated != 1 {
            return Err(AppError::internal("a transfer step changed no row"));
        }
        let after = reload(&mut tx, org, id).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: match step.step {
                    TransferStep::Submit => "transfers.transfer.submitted",
                    TransferStep::Approve => "transfers.transfer.approved",
                    TransferStep::Reject => "transfers.transfer.rejected",
                    TransferStep::Cancel => "transfers.transfer.cancelled",
                },
                object_type: "transfer",
                object_id: Some(id.as_uuid()),
                reason: comment,
                changes: json!({"number": after.number, "from": before.status, "to": next}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn dispatch_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        input: &DispatchInput,
        pricing: &PricingInForce,
    ) -> AppResult<Transfer> {
        const SCOPE: &str = "transfers.dispatch";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(t) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(t);
        }
        let t = load_transfer(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("transfer"))?;
        check_version(t.version, input.expected_version)?;
        not_in(&t, TransferStatus::Approved, "dispatched")?;
        let site = t.from_branch;
        let units = base_units(&mut tx, org, &t).await?;

        // Every pick: a batch of the line's SKU at a live sender location outside transit.
        let mut taken: BTreeMap<(LocationId, SkuId, BatchId), (usize, i64)> = BTreeMap::new();
        let mut moved: BTreeMap<(SkuId, BatchId), i64> = BTreeMap::new();
        let mut picks = Vec::with_capacity(input.picks.len());
        for (i, p) in input.picks.iter().enumerate() {
            let line = t
                .lines
                .iter()
                .find(|l| l.line_no == p.line_no)
                .ok_or_else(|| pick_field(i, "line_no", "is not a line of this transfer"))?;
            let batch_sku: Option<Uuid> = sqlx::query_scalar(
                "SELECT sku_id FROM batches WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(p.batch.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            match batch_sku {
                None => return Err(pick_field(i, "batch_id", "no such batch")),
                Some(s) if s != line.sku_id.as_uuid() => {
                    return Err(pick_field(i, "batch_id", "not a batch of the line's SKU"));
                }
                Some(_) => {}
            }
            let location: Option<(Uuid, String, bool, String)> = sqlx::query_as(
                "SELECT branch_id, location_type::text, active, code FROM locations
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(p.location.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            match &location {
                None => return Err(pick_field(i, "location_id", "no such location")),
                Some((b, _, _, _)) if *b != site.as_uuid() => {
                    return Err(pick_field(
                        i,
                        "location_id",
                        "not a location of the supplying site",
                    ));
                }
                Some((_, kind, _, _)) if kind == "transit" || kind == "dispatch" => {
                    return Err(pick_field(i, "location_id", "pick from a store location"));
                }
                Some((_, _, false, _)) => {
                    return Err(pick_field(i, "location_id", "the location is inactive"));
                }
                Some(_) => {}
            }
            if batch_expired(&mut tx, p.batch, site).await? {
                return Err(pick_field(
                    i,
                    "batch_id",
                    "the batch has expired; expired stock is not transferred",
                ));
            }
            let base = p
                .quantity
                .checked_mul(per_unit(line)?)
                .ok_or_else(|| pick_field(i, "quantity", "is too large"))?;
            let e = taken
                .entry((p.location, line.sku_id, p.batch))
                .or_insert((i, 0));
            e.1 += base;
            *moved.entry((line.sku_id, p.batch)).or_insert(0) += base;
            picks.push((p, line));
        }
        // Enough available stock of each batch at each location.
        for ((location, sku, batch), (i, wanted)) in &taken {
            let on_hand: Option<i64> = sqlx::query_scalar(
                "SELECT quantity FROM stock_balances
                 WHERE organization_id = $1 AND location_id = $2 AND sku_id = $3
                   AND batch_id = $4 AND bucket = 'available'",
            )
            .bind(org.as_uuid())
            .bind(location.as_uuid())
            .bind(sku.as_uuid())
            .bind(batch.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            let on_hand = on_hand.unwrap_or(0);
            if on_hand < *wanted {
                return Err(AppError::Precondition {
                    code: "INSUFFICIENT_STOCK",
                    message: format!(
                        "pick {}: {on_hand} {} available in this batch at this location, \
                         {wanted} picked",
                        i + 1,
                        units.get(sku).map_or("base units", String::as_str)
                    ),
                });
            }
            // Stock promised to customers stays (ADR 0015); the posting re-checks under the lock.
            let reserved =
                super::reservations::balance_reserved(&mut tx, org, *location, *sku, *batch)
                    .await?;
            if on_hand - reserved < *wanted {
                return Err(super::reservations::stock_reserved(Some(format!(
                    "pick {}: {on_hand} {} available in this batch at this location, {reserved} \
                     of them reserved for orders, {wanted} picked",
                    i + 1,
                    units.get(sku).map_or("base units", String::as_str)
                ))));
            }
        }

        // Prices: the organization average now, plus the transfer markup (BD-20).
        let mut prices = BTreeMap::new();
        for line in &t.lines {
            if !input.picks.iter().any(|p| p.line_no == line.line_no) {
                continue;
            }
            let average: Option<String> = sqlx::query_scalar(
                "SELECT average_cost::text FROM sku_costs
                 WHERE organization_id = $1 AND sku_id = $2",
            )
            .bind(org.as_uuid())
            .bind(line.sku_id.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .flatten();
            let average = average.as_deref().map(decimal).transpose()?;
            let price = rules::transfer_price(average, per_unit(line)?, &pricing.settings)
                .ok_or_else(|| AppError::Precondition {
                    code: "NO_COST",
                    message: format!(
                        "line {}: the SKU has no average cost yet, so it has no transfer \
                         price; receive it at the main warehouse first",
                        line.line_no
                    ),
                })?;
            prices.insert(line.line_no, price);
        }

        let transit = transit_location(&mut tx, org, site).await?;
        let mut entries = BTreeMap::new();
        for ((location, sku, batch), (_, base)) in &taken {
            entries.insert((*location, *sku, *batch, StockBucket::Available), -*base);
        }
        for ((sku, batch), base) in &moved {
            entries.insert((transit, *sku, *batch, StockBucket::Available), *base);
        }
        let posted = post(
            &mut tx,
            meta,
            user,
            site,
            PostingKind::TransferDispatch,
            (DISPATCH_SOURCE, id.as_uuid()),
            None,
            &entries,
            &units,
        )
        .await?;

        let mut next_pick: BTreeMap<i32, i16> = BTreeMap::new();
        for (p, line) in &picks {
            let n = next_pick.entry(line.line_no).or_insert(0);
            *n += 1;
            sqlx::query(
                "INSERT INTO transfer_picks (transfer_id, organization_id, line_no, pick_no,
                     sku_id, batch_id, from_location_id, quantity)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(id.as_uuid())
            .bind(org.as_uuid())
            .bind(line.line_no)
            .bind(*n)
            .bind(line.sku_id.as_uuid())
            .bind(p.batch.as_uuid())
            .bind(p.location.as_uuid())
            .bind(p.quantity)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        for (line_no, price) in &prices {
            sqlx::query(
                "UPDATE transfer_lines SET average_cost = $3::numeric,
                     transfer_unit_cost = $4::numeric, transfer_price = $5::numeric
                 WHERE transfer_id = $1 AND line_no = $2",
            )
            .bind(id.as_uuid())
            .bind(line_no)
            .bind(price.average_cost.to_string())
            .bind(price.unit_cost.to_string())
            .bind(price.price.to_string())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        sqlx::query(
            "UPDATE transfers SET status = 'dispatched', dispatched_by = $3,
                 dispatched_at = now(), dispatch_posting_id = $4, settings_proposal_id = $5,
                 updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(user.as_uuid())
        .bind(posted.id.as_uuid())
        .bind(pricing.version.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(transfer_error)?;
        let after = reload(&mut tx, org, id).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "transfers.transfer.dispatched",
                object_type: "transfer",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({
                    "number": after.number, "posting_id": posted.id,
                    "site_seq": posted.site_seq, "settings_proposal_id": pricing.version,
                    "lines": after.lines.iter().map(|l| json!({
                        "line_no": l.line_no, "dispatched": l.dispatched(),
                        "average_cost": l.average_cost.map(|d| d.to_string()),
                        "transfer_unit_cost": l.transfer_unit_cost.map(|d| d.to_string()),
                        "transfer_price": l.transfer_price.map(|d| d.to_string()),
                    })).collect::<Vec<_>>(),
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        commit_ledger(tx).await?;
        Ok(after)
    }

    async fn receive_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        input: &ReceiveInput,
        pricing: &PricingInForce,
    ) -> AppResult<Transfer> {
        const SCOPE: &str = "transfers.receive";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(t) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(t);
        }
        let t = load_transfer(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("transfer"))?;
        check_version(t.version, input.expected_version)?;
        not_in(&t, TransferStatus::Dispatched, "received")?;
        let location = receiving_location(&mut tx, org, t.to_branch, input.location).await?;
        let units = base_units(&mut tx, org, &t).await?;
        let transit = transit_location(&mut tx, org, t.from_branch).await?;

        let mut release = BTreeMap::new();
        let mut receipt = BTreeMap::new();
        let mut arriving: BTreeMap<SkuId, (i64, Decimal)> = BTreeMap::new();
        let mut updates = Vec::new();
        for line in &t.lines {
            for pick in &line.picks {
                let given: Vec<_> = input
                    .picks
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.line_no == line.line_no && r.pick_no == pick.pick_no)
                    .collect();
                let [(i, r)] = given.as_slice() else {
                    return Err(AppError::field(
                        "picks",
                        format!(
                            "give what arrived of every dispatched batch once (line {}, batch {})",
                            line.line_no, pick.lot_number
                        ),
                    ));
                };
                rules::receipt_split(pick.quantity, r.received, r.damaged)
                    .map_err(|e| pick_field(*i, e.field, e.message))?;
                let per = per_unit(line)?;
                let received = r.received * per;
                let damaged = r.damaged * per;
                if received > 0 && batch_expired(&mut tx, pick.batch_id, t.to_branch).await? {
                    return Err(pick_field(
                        *i,
                        "received",
                        "the batch has expired at this branch: record it as damaged",
                    ));
                }
                *release
                    .entry((transit, line.sku_id, pick.batch_id, StockBucket::Available))
                    .or_insert(0) -= received + damaged;
                *receipt
                    .entry((location, line.sku_id, pick.batch_id, StockBucket::Available))
                    .or_insert(0) += received;
                *receipt
                    .entry((location, line.sku_id, pick.batch_id, StockBucket::Damaged))
                    .or_insert(0) += damaged;
                if received + damaged > 0 {
                    let unit_cost = line.transfer_unit_cost.ok_or_else(|| {
                        AppError::internal("a dispatched line has no transfer cost")
                    })?;
                    let a = arriving.entry(line.sku_id).or_insert((0, unit_cost));
                    a.0 += received + damaged;
                }
                updates.push((line.line_no, pick.pick_no, r.received, r.damaged));
            }
        }
        if input.picks.len() != updates.len() {
            return Err(AppError::field(
                "picks",
                "name only batches dispatched on this transfer",
            ));
        }
        if receipt.values().all(|q| *q == 0) {
            return Err(AppError::field(
                "picks",
                "nothing arrived: record what was received or damaged; a transfer that never \
                 arrived stays dispatched until it is found or written off",
            ));
        }

        let moves = cost_moves(&mut tx, org, t.to_branch, &arriving, pricing).await?;
        let released = post(
            &mut tx,
            meta,
            user,
            t.from_branch,
            PostingKind::TransitRelease,
            (RELEASE_SOURCE, id.as_uuid()),
            None,
            &release,
            &units,
        )
        .await?;
        let received = post(
            &mut tx,
            meta,
            user,
            t.to_branch,
            PostingKind::TransferReceipt,
            (RECEIPT_SOURCE, id.as_uuid()),
            None,
            &receipt,
            &units,
        )
        .await?;
        let costs =
            apply_cost_moves(&mut tx, org, t.to_branch, id, received.id, user, &moves).await?;
        for (line_no, pick_no, got, damaged) in &updates {
            sqlx::query(
                "UPDATE transfer_picks SET received_quantity = $4, damaged_quantity = $5
                 WHERE transfer_id = $1 AND line_no = $2 AND pick_no = $3",
            )
            .bind(id.as_uuid())
            .bind(line_no)
            .bind(pick_no)
            .bind(got)
            .bind(damaged)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        sqlx::query(
            "UPDATE transfers SET status = 'received', received_by = $3, received_at = now(),
                 receiving_location_id = $4, release_posting_id = $5, receipt_posting_id = $6,
                 updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(user.as_uuid())
        .bind(location.as_uuid())
        .bind(released.id.as_uuid())
        .bind(received.id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(transfer_error)?;
        let after = reload(&mut tx, org, id).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "transfers.transfer.received",
                object_type: "transfer",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({
                    "number": after.number, "location_id": location,
                    "release_posting_id": released.id, "receipt_posting_id": received.id,
                    "open_short": after.open_short(),
                    "picks": updates.iter().map(|(l, p, r, d)| json!({
                        "line_no": l, "pick_no": p, "received": r, "damaged": d,
                    })).collect::<Vec<_>>(),
                    "branch_costs": costs,
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        commit_ledger(tx).await?;
        Ok(after)
    }

    async fn resolve_transfer(
        &self,
        meta: &CommandMeta,
        id: TransferId,
        input: &ResolveInput,
        pricing: &PricingInForce,
    ) -> AppResult<Transfer> {
        const SCOPE: &str = "transfers.resolve";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(t) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(t);
        }
        let t = load_transfer(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("transfer"))?;
        check_version(t.version, input.expected_version)?;
        not_in(&t, TransferStatus::Received, "resolved")?;
        let line = t
            .lines
            .iter()
            .find(|l| l.line_no == input.line_no)
            .ok_or_else(|| AppError::field("line_no", "is not a line of this transfer"))?;
        let pick = line
            .picks
            .iter()
            .find(|p| p.pick_no == input.pick_no)
            .ok_or_else(|| AppError::field("pick_no", "is not a dispatched batch of this line"))?;
        rules::resolution(pick.open_short(), input.quantity)
            .map_err(|e| AppError::field(e.field, e.message))?;
        let base = input.quantity * per_unit(line)?;
        let units = base_units(&mut tx, org, &t).await?;
        let transit = transit_location(&mut tx, org, t.from_branch).await?;
        let resolution = TransferResolutionId::new();
        let reason = input.reason.trim();

        let release = BTreeMap::from([(
            (transit, line.sku_id, pick.batch_id, StockBucket::Available),
            -base,
        )]);
        let mut costs = Vec::new();
        let (released, received) = match input.kind {
            ResolutionKind::Lost => {
                let released = post(
                    &mut tx,
                    meta,
                    user,
                    t.from_branch,
                    PostingKind::TransitRelease,
                    (RESOLUTION_SOURCE, resolution.as_uuid()),
                    Some(reason),
                    &release,
                    &units,
                )
                .await?;
                (released, None)
            }
            ResolutionKind::Found => {
                let location = t
                    .receiving_location_id
                    .ok_or_else(|| AppError::internal("a received transfer has no location"))?;
                if batch_expired(&mut tx, pick.batch_id, t.to_branch).await? {
                    return Err(AppError::Precondition {
                        code: "BATCH_EXPIRED",
                        message: "the batch has expired at the branch; write the quantity off \
                                  as lost instead"
                            .into(),
                    });
                }
                let unit_cost = line
                    .transfer_unit_cost
                    .ok_or_else(|| AppError::internal("a dispatched line has no transfer cost"))?;
                let moves = cost_moves(
                    &mut tx,
                    org,
                    t.to_branch,
                    &BTreeMap::from([(line.sku_id, (base, unit_cost))]),
                    pricing,
                )
                .await?;
                let released = post(
                    &mut tx,
                    meta,
                    user,
                    t.from_branch,
                    PostingKind::TransitRelease,
                    (RESOLUTION_SOURCE, resolution.as_uuid()),
                    Some(reason),
                    &release,
                    &units,
                )
                .await?;
                let receipt = BTreeMap::from([(
                    (location, line.sku_id, pick.batch_id, StockBucket::Available),
                    base,
                )]);
                let received = post(
                    &mut tx,
                    meta,
                    user,
                    t.to_branch,
                    PostingKind::TransferReceipt,
                    (RESOLUTION_RECEIPT_SOURCE, resolution.as_uuid()),
                    Some(reason),
                    &receipt,
                    &units,
                )
                .await?;
                costs = apply_cost_moves(&mut tx, org, t.to_branch, id, received.id, user, &moves)
                    .await?;
                (released, Some(received))
            }
        };
        sqlx::query(
            "UPDATE transfer_picks SET
                 found_quantity = found_quantity + CASE WHEN $4 THEN $5 ELSE 0 END,
                 lost_quantity = lost_quantity + CASE WHEN $4 THEN 0 ELSE $5 END
             WHERE transfer_id = $1 AND line_no = $2 AND pick_no = $3",
        )
        .bind(id.as_uuid())
        .bind(line.line_no)
        .bind(pick.pick_no)
        .bind(input.kind == ResolutionKind::Found)
        .bind(input.quantity)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "INSERT INTO transfer_resolutions (id, organization_id, transfer_id, line_no,
                 pick_no, kind, quantity, reason, sender_posting_id, receipt_posting_id,
                 resolved_by)
             VALUES ($1, $2, $3, $4, $5, $6::transfer_resolution_kind, $7, $8, $9, $10, $11)",
        )
        .bind(resolution.as_uuid())
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(line.line_no)
        .bind(pick.pick_no)
        .bind(input.kind.as_str())
        .bind(input.quantity)
        .bind(reason)
        .bind(released.id.as_uuid())
        .bind(received.as_ref().map(|p| p.id.as_uuid()))
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "UPDATE transfers SET updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(transfer_error)?;
        let after = reload(&mut tx, org, id).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "transfers.transfer.resolved",
                object_type: "transfer",
                object_id: Some(id.as_uuid()),
                reason: Some(reason),
                changes: json!({
                    "number": after.number, "resolution_id": resolution,
                    "line_no": line.line_no, "pick_no": pick.pick_no, "kind": input.kind,
                    "quantity": input.quantity, "sender_posting_id": released.id,
                    "receipt_posting_id": received.as_ref().map(|p| p.id),
                    "open_short": after.open_short(), "branch_costs": costs,
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        commit_ledger(tx).await?;
        Ok(after)
    }

    async fn get_transfer(
        &self,
        organization: OrganizationId,
        id: TransferId,
    ) -> AppResult<Option<Transfer>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_transfer(&mut conn, organization, id, false).await
    }

    async fn list_transfers(
        &self,
        organization: OrganizationId,
        filter: &TransferFilter,
    ) -> AppResult<Vec<TransferSummary>> {
        let visible: Option<Vec<Uuid>> = filter
            .visible
            .as_ref()
            .map(|v| v.iter().map(|b| b.as_uuid()).collect());
        let rows = sqlx::query(
            "SELECT t.id, t.number, t.from_branch_id, t.to_branch_id, t.status::text AS status,
                    t.created_by, t.created_at, t.dispatched_at, t.received_at, t.version,
                    (SELECT count(*) FROM transfer_lines l WHERE l.transfer_id = t.id)
                        AS line_count,
                    (SELECT COALESCE(sum(p.quantity - p.received_quantity - p.damaged_quantity
                                         - p.found_quantity - p.lost_quantity), 0)::bigint
                     FROM transfer_picks p
                     WHERE p.transfer_id = t.id AND p.received_quantity IS NOT NULL)
                        AS open_short
             FROM transfers t
             WHERE t.organization_id = $1
               AND ($2::transfer_status IS NULL OR t.status = $2::transfer_status)
               AND ($3::uuid IS NULL OR t.from_branch_id = $3 OR t.to_branch_id = $3)
               AND ($4::uuid[] IS NULL OR t.from_branch_id = ANY($4)
                    OR t.to_branch_id = ANY($4))
               AND ($5::integer IS NULL OR t.number < $5)
               AND (NOT $6 OR EXISTS (
                    SELECT 1 FROM transfer_picks p
                    WHERE p.transfer_id = t.id AND p.received_quantity IS NOT NULL
                      AND p.quantity > p.received_quantity + p.damaged_quantity
                                       + p.found_quantity + p.lost_quantity))
             ORDER BY t.number DESC
             LIMIT $7",
        )
        .bind(organization.as_uuid())
        .bind(filter.status.map(TransferStatus::as_str))
        .bind(filter.branch.map(|b| b.as_uuid()))
        .bind(visible)
        .bind(filter.before)
        .bind(filter.open_short)
        .bind(i64::from(filter.limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let status: String = r.try_get("status").map_err(db)?;
                Ok(TransferSummary {
                    id: TransferId::from_uuid(uid(r, "id")?),
                    number: r.try_get("number").map_err(db)?,
                    from_branch: BranchId::from_uuid(uid(r, "from_branch_id")?),
                    to_branch: BranchId::from_uuid(uid(r, "to_branch_id")?),
                    status: stored(&status)?,
                    line_count: r.try_get("line_count").map_err(db)?,
                    open_short: r.try_get("open_short").map_err(db)?,
                    created_by: UserId::from_uuid(uid(r, "created_by")?),
                    created_at: r.try_get("created_at").map_err(db)?,
                    dispatched_at: r.try_get("dispatched_at").map_err(db)?,
                    received_at: r.try_get("received_at").map_err(db)?,
                    version: r.try_get("version").map_err(db)?,
                })
            })
            .collect()
    }

    async fn branch_costs(
        &self,
        organization: OrganizationId,
        skus: &[SkuId],
        branches: &[BranchId],
    ) -> AppResult<Vec<BranchCost>> {
        let skus: Vec<Uuid> = skus.iter().map(|s| s.as_uuid()).collect();
        let branches: Vec<Uuid> = branches.iter().map(|b| b.as_uuid()).collect();
        let rows = sqlx::query(
            "SELECT branch_id, sku_id, average_cost::text AS average_cost,
                    last_unit_cost::text AS last_unit_cost, last_transfer_id
             FROM branch_sku_costs
             WHERE organization_id = $1 AND sku_id = ANY($2)
               AND (cardinality($3::uuid[]) = 0 OR branch_id = ANY($3))",
        )
        .bind(organization.as_uuid())
        .bind(&skus)
        .bind(&branches)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let average: String = r.try_get("average_cost").map_err(db)?;
                let last: String = r.try_get("last_unit_cost").map_err(db)?;
                Ok(BranchCost {
                    branch: BranchId::from_uuid(uid(r, "branch_id")?),
                    sku: SkuId::from_uuid(uid(r, "sku_id")?),
                    average_cost: decimal(&average)?,
                    last_unit_cost: decimal(&last)?,
                    last_transfer_id: TransferId::from_uuid(uid(r, "last_transfer_id")?),
                })
            })
            .collect()
    }
}
