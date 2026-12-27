//! SKU costing (BD-07): each posted goods receipt line's landed cost, and the moving
//! weighted-average cost per SKU in the organization's one cost pool.
//!
//! The average moves inside the receipt's posting transaction (and inside a reversal of that
//! posting), under a row lock on the SKU's `sku_costs` row taken in SKU order, so receipts
//! of one SKU at any site take turns and none averages over stock it cannot see.

use std::collections::BTreeMap;

use medina_application::context::CommandMeta;
use medina_application::ports::costing::{CostChange, CostChangePage, CostStore, SkuCost};
use medina_application::ports::inventory::Posting;
use medina_application::ports::procurement::PurchaseOrder;
use medina_application::ports::receiving::GoodsReceipt;
use medina_application::{AppError, AppResult};
use medina_domain::costing::{
    CostChangeKind, CostLine, CostingError, average_after_receipt, average_after_reversal,
    landed_costs_with_vat, round_cost,
};
use medina_domain::finance::vat_class::VatClass;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    CostChangeId, GoodsReceiptId, OrganizationId, PostingId, SkuId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::support::{AuditEntry, audit_meta, db};

fn decimal(text: &str) -> AppResult<Decimal> {
    Decimal::from_str_exact(text).map_err(AppError::internal)
}

fn opt_decimal(row: &PgRow, column: &str) -> AppResult<Option<Decimal>> {
    let text: Option<String> = row.try_get(column).map_err(db)?;
    text.as_deref().map(decimal).transpose()
}

fn costing_error(e: CostingError) -> AppError {
    match e {
        CostingError::NoValueToSpread => AppError::field(
            "landed_costs",
            "the receipt's goods have no value to spread landed costs over; remove them or \
             enter the invoice prices",
        ),
        other => AppError::internal(other),
    }
}

/// A receipt line's price per order unit and where it came from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LinePrice {
    pub price: Option<Decimal>,
    pub source: &'static str,
}

/// Each line's price: the invoice price entered on the receipt, else the order line's agreed
/// price. A line receiving ordered goods with neither is `COST_UNKNOWN`: the average is never
/// moved by stock of unknown cost. A line of free goods alone needs no price.
pub(crate) fn line_prices(
    receipt: &GoodsReceipt,
    order: &PurchaseOrder,
) -> AppResult<Vec<LinePrice>> {
    receipt
        .lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let ordered = order
                .lines
                .iter()
                .find(|l| l.line_no == line.order_line_no)
                .ok_or_else(|| AppError::internal("a receipt line's order line vanished"))?;
            match (line.unit_price, ordered.unit_price) {
                (Some(p), _) => Ok(LinePrice {
                    price: Some(p),
                    source: "receipt",
                }),
                (None, Some(p)) => Ok(LinePrice {
                    price: Some(p),
                    source: "order",
                }),
                (None, None) if line.quantity == 0 => Ok(LinePrice {
                    price: None,
                    source: "none",
                }),
                (None, None) => Err(AppError::Precondition {
                    code: "COST_UNKNOWN",
                    message: format!(
                        "line {i}: order line {} has no agreed price; enter the invoice price \
                         (unit_price, KES ex-VAT per {}) on the receipt line",
                        ordered.line_no, ordered.unit_code
                    ),
                }),
            }
        })
        .collect()
}

/// The SKU's cost row, created when missing, locked until the transaction ends.
struct LockedCost {
    average: Option<Decimal>,
    last_receipt: Option<Uuid>,
}

async fn lock_cost(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
) -> AppResult<LockedCost> {
    sqlx::query(
        "INSERT INTO sku_costs (organization_id, sku_id) VALUES ($1, $2)
         ON CONFLICT (organization_id, sku_id) DO NOTHING",
    )
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    let row = sqlx::query(
        "SELECT average_cost::text AS average_cost, last_goods_receipt_id FROM sku_costs
         WHERE organization_id = $1 AND sku_id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    Ok(LockedCost {
        average: opt_decimal(&row, "average_cost")?,
        last_receipt: row.try_get("last_goods_receipt_id").map_err(db)?,
    })
}

/// The organization's stock of the SKU: every bucket at every site, base units. Read after
/// the lock, so it includes every receipt of the SKU that took its turn before.
async fn on_hand(conn: &mut PgConnection, org: OrganizationId, sku: SkuId) -> AppResult<i64> {
    sqlx::query_scalar(
        "SELECT COALESCE(sum(quantity), 0)::bigint FROM stock_balances
         WHERE organization_id = $1 AND sku_id = $2",
    )
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)
}

struct Change {
    kind: CostChangeKind,
    receipt: GoodsReceiptId,
    posting: PostingId,
    on_hand_before: i64,
    quantity: i64,
    value: Decimal,
    unit_cost: Decimal,
    average_before: Option<Decimal>,
    average_after: Decimal,
}

async fn record(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    sku: SkuId,
    c: &Change,
) -> AppResult<()> {
    let id = CostChangeId::new();
    sqlx::query(
        "INSERT INTO sku_cost_changes (id, organization_id, sku_id, kind, goods_receipt_id,
             posting_id, on_hand_before, quantity, value, unit_cost, average_before,
             average_after, changed_by)
         VALUES ($1, $2, $3, $4::cost_change_kind, $5, $6, $7, $8, $9::numeric, $10::numeric,
             $11::numeric, $12::numeric, $13)",
    )
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(sku.as_uuid())
    .bind(c.kind.as_str())
    .bind(c.receipt.as_uuid())
    .bind(c.posting.as_uuid())
    .bind(c.on_hand_before)
    .bind(c.quantity)
    .bind(c.value.to_string())
    .bind(c.unit_cost.to_string())
    .bind(c.average_before.map(|a| a.to_string()))
    .bind(c.average_after.to_string())
    .bind(user.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    let text = |d: Decimal| d.to_string();
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action: "pricing.sku_cost.changed",
            object_type: "sku",
            object_id: Some(sku.as_uuid()),
            reason: None,
            changes: json!({
                "change_id": id, "kind": c.kind, "goods_receipt_id": c.receipt,
                "posting_id": c.posting, "on_hand_before": c.on_hand_before,
                "quantity": c.quantity, "value": text(c.value),
                "unit_cost": text(c.unit_cost),
                "before": c.average_before.map(text), "after": text(c.average_after),
            }),
        },
    )
    .await
}

/// Costs a receipt being posted, inside its transaction, after its ledger posting and
/// before it is marked posted: each line's landed cost (charges spread by value), then each
/// SKU's average, in SKU order.
pub(crate) async fn cost_receipt(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    receipt: &GoodsReceipt,
    prices: &[LinePrice],
    posted: &Posting,
) -> AppResult<()> {
    let org = meta.organization_id;
    let mut lines = Vec::with_capacity(receipt.lines.len());
    for (i, (line, price)) in receipt.lines.iter().zip(prices).enumerate() {
        let entry = posted
            .lines
            .iter()
            .find(|e| usize::try_from(e.line_no).ok() == Some(i + 1))
            .ok_or_else(|| AppError::internal("a receipt line has no ledger entry"))?;
        let goods_value = price
            .price
            .map(|p| p.checked_mul(Decimal::from(line.quantity)))
            .unwrap_or(Some(Decimal::ZERO))
            .ok_or_else(|| AppError::internal("goods value overflow"))?;
        lines.push(CostLine {
            goods_value,
            base_quantity: entry.quantity,
        });
    }
    let charges: Decimal = receipt.landed_costs.iter().map(|c| c.amount).sum();
    let vat: Decimal = receipt
        .landed_costs
        .iter()
        .filter_map(|c| c.vat_amount)
        .sum();
    // VAT on the charges is claimed back only for goods whose approved class allows it; an
    // exempt or unclassified line carries its share as cost (plan `finance-revision` 10B).
    let mut recoverable = Vec::with_capacity(receipt.lines.len());
    if vat > Decimal::ZERO {
        for line in &receipt.lines {
            let class: Option<String> = sqlx::query_scalar(
                "SELECT product_vat_class_on($1, s.product_id, $3)
                 FROM skus s WHERE s.organization_id = $1 AND s.id = $2",
            )
            .bind(org.as_uuid())
            .bind(line.sku_id.as_uuid())
            .bind(receipt.received_on)
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
            recoverable.push(
                class
                    .and_then(|c| c.parse::<VatClass>().ok())
                    .is_some_and(VatClass::vat_recoverable),
            );
        }
    }
    let costs = landed_costs_with_vat(&lines, charges, vat, &recoverable).map_err(costing_error)?;

    let mut by_sku: BTreeMap<SkuId, (i64, Decimal)> = BTreeMap::new();
    for (((line, price), cost), costed) in receipt.lines.iter().zip(prices).zip(&costs).zip(&lines)
    {
        sqlx::query(
            "INSERT INTO goods_receipt_line_costs (goods_receipt_id, line_no, organization_id,
                 sku_id, base_quantity, unit_price, price_source, goods_value, charges,
                 landed_value, unit_cost, unrecoverable_vat)
             VALUES ($1, $2, $3, $4, $5, $6::numeric, $7, $8::numeric, $9::numeric,
                 $10::numeric, $11::numeric, $12::numeric)",
        )
        .bind(receipt.id.as_uuid())
        .bind(line.line_no)
        .bind(org.as_uuid())
        .bind(line.sku_id.as_uuid())
        .bind(costed.base_quantity)
        .bind(price.price.map(|p| p.to_string()))
        .bind(price.source)
        .bind(cost.goods_value.to_string())
        .bind(cost.charges.to_string())
        .bind(cost.landed_value.to_string())
        .bind(cost.unit_cost.to_string())
        .bind(cost.unrecoverable_vat.to_string())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
        let sum = by_sku.entry(line.sku_id).or_insert((0, Decimal::ZERO));
        sum.0 += costed.base_quantity;
        sum.1 += cost.landed_value;
    }

    for (sku, (quantity, value)) in by_sku {
        let locked = lock_cost(conn, org, sku).await?;
        // This receipt's entries are already in the balances.
        let before = on_hand(conn, org, sku).await? - quantity;
        let average = average_after_receipt(before, locked.average, quantity, value)
            .map_err(costing_error)?;
        let unit_cost = round_cost(value / Decimal::from(quantity));
        sqlx::query(
            "UPDATE sku_costs SET average_cost = $3::numeric, last_receipt_cost = $4::numeric,
                 last_goods_receipt_id = $5, last_received_on = $6, version = version + 1,
                 updated_at = now()
             WHERE organization_id = $1 AND sku_id = $2",
        )
        .bind(org.as_uuid())
        .bind(sku.as_uuid())
        .bind(average.to_string())
        .bind(unit_cost.to_string())
        .bind(receipt.id.as_uuid())
        .bind(receipt.received_on)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
        record(
            conn,
            meta,
            user,
            sku,
            &Change {
                kind: CostChangeKind::Receipt,
                receipt: receipt.id,
                posting: posted.id,
                on_hand_before: before,
                quantity,
                value,
                unit_cost,
                average_before: locked.average,
                average_after: average,
            },
        )
        .await?;
    }
    Ok(())
}

/// Takes a reversed receipt's contribution back out of each SKU's average, inside the
/// reversal's transaction after its entries are written (BD-07; see
/// `costing::average_after_reversal` for when the units leave at the average instead).
/// A receipt posted before costing existed has nothing to take out.
pub(crate) async fn reverse_receipt_cost(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    receipt: GoodsReceiptId,
    reversal: PostingId,
) -> AppResult<()> {
    let org = meta.organization_id;
    let rows = sqlx::query(
        "SELECT sku_id, quantity, value::text AS value FROM sku_cost_changes
         WHERE organization_id = $1 AND goods_receipt_id = $2 AND kind = 'receipt'
         ORDER BY sku_id",
    )
    .bind(org.as_uuid())
    .bind(receipt.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for row in &rows {
        let sku = SkuId::from_uuid(row.try_get("sku_id").map_err(db)?);
        let quantity: i64 = row.try_get("quantity").map_err(db)?;
        let value = decimal(&row.try_get::<String, _>("value").map_err(db)?)?;
        let locked = lock_cost(conn, org, sku).await?;
        let average = locked
            .average
            .ok_or_else(|| AppError::internal("a costed SKU has no average"))?;
        // The reversal's entries are already out of the balances.
        let before = on_hand(conn, org, sku).await? + quantity;
        let r = average_after_reversal(before, average, quantity, value).map_err(costing_error)?;
        // The last receipt cost falls back to the latest receipt still standing.
        let last: Option<(Option<String>, Option<Uuid>, Option<Date>)> =
            if locked.last_receipt == Some(receipt.as_uuid()) {
                let row = sqlx::query(
                    "SELECT c.unit_cost::text AS unit_cost, c.goods_receipt_id, g.received_on
                     FROM sku_cost_changes c
                     JOIN goods_receipts g
                       ON g.organization_id = c.organization_id AND g.id = c.goods_receipt_id
                     WHERE c.organization_id = $1 AND c.sku_id = $2 AND c.kind = 'receipt'
                       AND c.goods_receipt_id <> $3
                       AND NOT EXISTS (
                           SELECT 1 FROM sku_cost_changes r
                           WHERE r.organization_id = c.organization_id AND r.sku_id = c.sku_id
                             AND r.goods_receipt_id = c.goods_receipt_id
                             AND r.kind = 'receipt_reversal')
                     ORDER BY c.id DESC LIMIT 1",
                )
                .bind(org.as_uuid())
                .bind(sku.as_uuid())
                .bind(receipt.as_uuid())
                .fetch_optional(&mut *conn)
                .await
                .map_err(db)?;
                Some(match row {
                    Some(row) => (
                        row.try_get("unit_cost").map_err(db)?,
                        row.try_get("goods_receipt_id").map_err(db)?,
                        row.try_get("received_on").map_err(db)?,
                    ),
                    None => (None, None, None),
                })
            } else {
                None
            };
        sqlx::query(
            "UPDATE sku_costs SET average_cost = $3::numeric,
                 last_receipt_cost = CASE WHEN $4 THEN $5::numeric ELSE last_receipt_cost END,
                 last_goods_receipt_id = CASE WHEN $4 THEN $6 ELSE last_goods_receipt_id END,
                 last_received_on = CASE WHEN $4 THEN $7 ELSE last_received_on END,
                 version = version + 1, updated_at = now()
             WHERE organization_id = $1 AND sku_id = $2",
        )
        .bind(org.as_uuid())
        .bind(sku.as_uuid())
        .bind(r.average.to_string())
        .bind(last.is_some())
        .bind(last.as_ref().and_then(|l| l.0.clone()))
        .bind(last.as_ref().and_then(|l| l.1))
        .bind(last.as_ref().and_then(|l| l.2))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
        record(
            conn,
            meta,
            user,
            sku,
            &Change {
                kind: CostChangeKind::ReceiptReversal,
                receipt,
                posting: reversal,
                on_hand_before: before,
                quantity: -quantity,
                value: -r.value_removed,
                unit_cost: round_cost(r.value_removed / Decimal::from(quantity)),
                average_before: Some(average),
                average_after: r.average,
            },
        )
        .await?;
    }
    Ok(())
}

fn change_row(row: &PgRow) -> AppResult<CostChange> {
    let kind: String = row.try_get("kind").map_err(db)?;
    Ok(CostChange {
        id: CostChangeId::from_uuid(row.try_get("id").map_err(db)?),
        kind: kind.parse().map_err(AppError::internal)?,
        goods_receipt_id: GoodsReceiptId::from_uuid(row.try_get("goods_receipt_id").map_err(db)?),
        goods_receipt_number: row.try_get("number").map_err(db)?,
        posting_id: PostingId::from_uuid(row.try_get("posting_id").map_err(db)?),
        on_hand_before: row.try_get("on_hand_before").map_err(db)?,
        quantity: row.try_get("quantity").map_err(db)?,
        value: decimal(&row.try_get::<String, _>("value").map_err(db)?)?,
        unit_cost: decimal(&row.try_get::<String, _>("unit_cost").map_err(db)?)?,
        average_before: opt_decimal(row, "average_before")?,
        average_after: decimal(&row.try_get::<String, _>("average_after").map_err(db)?)?,
        changed_by: UserId::from_uuid(row.try_get("changed_by").map_err(db)?),
        changed_at: row.try_get("changed_at").map_err(db)?,
    })
}

impl CostStore for PgDirectory {
    async fn sku_cost(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> AppResult<Option<SkuCost>> {
        let row = sqlx::query(
            "SELECT s.id, c.average_cost::text AS average_cost,
                    c.last_receipt_cost::text AS last_receipt_cost, c.last_goods_receipt_id,
                    g.number AS last_number, c.last_received_on, c.updated_at,
                    COALESCE(c.version, 0) AS version,
                    (SELECT COALESCE(sum(b.quantity), 0)::bigint FROM stock_balances b
                     WHERE b.organization_id = s.organization_id AND b.sku_id = s.id) AS on_hand
             FROM skus s
             LEFT JOIN sku_costs c ON c.organization_id = s.organization_id AND c.sku_id = s.id
             LEFT JOIN goods_receipts g
               ON g.organization_id = c.organization_id AND g.id = c.last_goods_receipt_id
             WHERE s.organization_id = $1 AND s.id = $2",
        )
        .bind(organization.as_uuid())
        .bind(sku.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let last: Option<Uuid> = row.try_get("last_goods_receipt_id").map_err(db)?;
        Ok(Some(SkuCost {
            sku_id: sku,
            average_cost: opt_decimal(&row, "average_cost")?,
            last_receipt_cost: opt_decimal(&row, "last_receipt_cost")?,
            last_goods_receipt_id: last.map(GoodsReceiptId::from_uuid),
            last_goods_receipt_number: row.try_get("last_number").map_err(db)?,
            last_received_on: row.try_get("last_received_on").map_err(db)?,
            on_hand: row.try_get("on_hand").map_err(db)?,
            updated_at: row.try_get("updated_at").map_err(db)?,
            version: row.try_get("version").map_err(db)?,
        }))
    }

    async fn cost_changes(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        before: Option<CostChangeId>,
        limit: u32,
    ) -> AppResult<CostChangePage> {
        let rows = sqlx::query(
            "SELECT c.id, c.kind::text AS kind, c.goods_receipt_id, g.number, c.posting_id,
                    c.on_hand_before, c.quantity, c.value::text AS value,
                    c.unit_cost::text AS unit_cost, c.average_before::text AS average_before,
                    c.average_after::text AS average_after, c.changed_by, c.changed_at
             FROM sku_cost_changes c
             JOIN goods_receipts g
               ON g.organization_id = c.organization_id AND g.id = c.goods_receipt_id
             WHERE c.organization_id = $1 AND c.sku_id = $2
               AND ($3::uuid IS NULL OR c.id < $3)
             ORDER BY c.id DESC LIMIT $4",
        )
        .bind(organization.as_uuid())
        .bind(sku.as_uuid())
        .bind(before.map(|b| b.as_uuid()))
        .bind(i64::from(limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows.iter().map(change_row).collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let next_before = if more {
            items.last().map(|c| c.id)
        } else {
            None
        };
        Ok(CostChangePage { items, next_before })
    }
}
