//! Balance holds (migration `20261226000010_balance_holds`, finance F3).

use std::collections::BTreeMap;

use medina_application::context::CommandMeta;
use medina_application::ports::balance_holds::{
    BalanceHold, BalanceHoldStore, CrossBranchUse, HoldFilter, HoldStatus, HoldUse, InvoiceDue,
    InvoiceUse, NewHold, OrderContext, OverdueItem,
};
use medina_application::ports::finance::NewMatch;
use medina_application::{AppError, AppResult};
use medina_domain::finance::money::Money;
use medina_domain::sales::orders::order_code;
use medina_domain::shared::ids::{
    BranchId, CustomerBalanceHoldId, CustomerId, FinanceLineId, OrganizationId, SalesInvoiceId,
    SalesOrderId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::customer_payments::CODE_SQL;
use super::finance::{match_in, parse_money, user};
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db,
};

const LIVE: &str = "('awaiting_approval', 'held')";

const INVOICE_CODE_SQL: &str = "('INV-' || i.year || '-' || CASE WHEN i.number < 100000
     THEN lpad(i.number::text, 5, '0') ELSE i.number::text END)";

fn money_of(r: &PgRow, column: &str) -> AppResult<Money> {
    parse_money(&r.try_get::<String, _>(column).map_err(db)?)
}

/// The database's refusals of a hold, as the API says them.
fn hold_refused(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, c)) => match c.as_str() {
            "customer_balance_holds_within" => AppError::Precondition {
                code: "BALANCE_TAKEN",
                message: "someone else has just used this money: look again at what is \
                          available"
                    .into(),
            },
            "customer_balance_holds_customer" => AppError::Precondition {
                code: "HOLD_MISMATCH",
                message: "the money is not this customer's, or the order is not theirs".into(),
            },
            "customer_balance_holds_overdue_other" => AppError::SelfApproval,
            "customer_balance_holds_fixed" => {
                AppError::InvalidState("the hold is finished and is not changed".into())
            }
            _ => db(e),
        },
        None => db(e),
    }
}

fn select_sql() -> String {
    format!(
        "SELECT h.id, h.customer_id, c.name AS customer_name, h.order_id, o.number AS order_number,
                h.source_line_id,
                CASE WHEN p.id IS NOT NULL THEN {CODE_SQL}
                     ELSE 'JE-' || e.year || '-' || CASE WHEN e.number < 100000
                          THEN lpad(e.number::text, 5, '0') ELSE e.number::text END
                END AS source_document,
                oi.entry_date AS source_date,
                h.amount::text AS amount_text, h.applied_amount::text AS applied_text,
                h.released_amount::text AS released_text,
                (h.amount - h.applied_amount - h.released_amount)::text AS remaining_text,
                h.status::text AS status, h.receiving_branch_id, rb.name AS receiving_branch_name,
                h.selling_branch_id, sb.name AS selling_branch_name, h.cross_branch, h.overdue,
                h.request_reason, h.agreed_by, h.requested_by,
                ru.display_name AS requested_by_name, h.requested_at, h.approved_by,
                au.display_name AS approved_by_name, h.approved_at, h.self_approved,
                lu.display_name AS released_by_name, h.released_at, h.release_reason, h.version
         FROM customer_balance_holds h
         JOIN customers c ON c.id = h.customer_id
         JOIN sales_orders o ON o.id = h.order_id
         JOIN finance_open_items oi ON oi.line_id = h.source_line_id
         JOIN finance_lines l ON l.id = h.source_line_id
         JOIN finance_entries e ON e.id = l.entry_id
         LEFT JOIN customer_payments p ON e.source_type = 'customer_payment' AND p.id = e.source_id
         LEFT JOIN branches rb ON rb.id = h.receiving_branch_id
         JOIN branches sb ON sb.id = h.selling_branch_id
         JOIN users ru ON ru.id = h.requested_by
         LEFT JOIN users au ON au.id = h.approved_by
         LEFT JOIN users lu ON lu.id = h.released_by"
    )
}

fn hold_row(r: &PgRow) -> AppResult<BalanceHold> {
    let status: String = r.try_get("status").map_err(db)?;
    Ok(BalanceHold {
        id: CustomerBalanceHoldId::from_uuid(r.try_get("id").map_err(db)?),
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        customer_name: r.try_get("customer_name").map_err(db)?,
        order_id: SalesOrderId::from_uuid(r.try_get("order_id").map_err(db)?),
        order_number: r.try_get("order_number").map_err(db)?,
        source_line_id: FinanceLineId::from_uuid(r.try_get("source_line_id").map_err(db)?),
        source_document: r.try_get("source_document").map_err(db)?,
        source_date: r.try_get("source_date").map_err(db)?,
        amount: money_of(r, "amount_text")?,
        applied: money_of(r, "applied_text")?,
        released: money_of(r, "released_text")?,
        remaining: money_of(r, "remaining_text")?,
        status: HoldStatus::parse(&status)
            .ok_or_else(|| AppError::internal("unknown hold status"))?,
        receiving_branch_id: r
            .try_get::<Option<Uuid>, _>("receiving_branch_id")
            .map_err(db)?
            .map(BranchId::from_uuid),
        receiving_branch_name: r.try_get("receiving_branch_name").map_err(db)?,
        selling_branch_id: BranchId::from_uuid(r.try_get("selling_branch_id").map_err(db)?),
        selling_branch_name: r.try_get("selling_branch_name").map_err(db)?,
        cross_branch: r.try_get("cross_branch").map_err(db)?,
        overdue: r.try_get("overdue").map_err(db)?,
        request_reason: r.try_get("request_reason").map_err(db)?,
        agreed_by: r.try_get("agreed_by").map_err(db)?,
        requested_by: UserId::from_uuid(r.try_get("requested_by").map_err(db)?),
        requested_by_name: r.try_get("requested_by_name").map_err(db)?,
        requested_at: r.try_get("requested_at").map_err(db)?,
        approved_by: r
            .try_get::<Option<Uuid>, _>("approved_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        approved_by_name: r.try_get("approved_by_name").map_err(db)?,
        approved_at: r.try_get("approved_at").map_err(db)?,
        self_approved: r.try_get("self_approved").map_err(db)?,
        released_by_name: r.try_get("released_by_name").map_err(db)?,
        released_at: r.try_get("released_at").map_err(db)?,
        release_reason: r.try_get("release_reason").map_err(db)?,
        uses: Vec::new(),
        version: r.try_get("version").map_err(db)?,
    })
}

/// Fills each hold's uses on invoices.
async fn with_uses(
    conn: &mut PgConnection,
    mut holds: Vec<BalanceHold>,
) -> AppResult<Vec<BalanceHold>> {
    if holds.is_empty() {
        return Ok(holds);
    }
    let ids: Vec<Uuid> = holds.iter().map(|h| h.id.as_uuid()).collect();
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT u.hold_id, u.invoice_id, {INVOICE_CODE_SQL} AS invoice_code,
                u.amount::text AS amount_text, u.used_at
         FROM customer_balance_hold_uses u
         JOIN sales_invoices i ON i.id = u.invoice_id
         WHERE u.hold_id = ANY($1)
         ORDER BY u.used_at, u.id"
    )))
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut by_hold: BTreeMap<Uuid, Vec<HoldUse>> = BTreeMap::new();
    for r in &rows {
        by_hold
            .entry(r.try_get("hold_id").map_err(db)?)
            .or_default()
            .push(HoldUse {
                invoice_id: SalesInvoiceId::from_uuid(r.try_get("invoice_id").map_err(db)?),
                invoice_code: r.try_get("invoice_code").map_err(db)?,
                amount: money_of(r, "amount_text")?,
                used_at: r.try_get("used_at").map_err(db)?,
            });
    }
    for h in &mut holds {
        h.uses = by_hold.remove(&h.id.as_uuid()).unwrap_or_default();
    }
    Ok(holds)
}

async fn load_holds(
    conn: &mut PgConnection,
    org: OrganizationId,
    ids: &[CustomerBalanceHoldId],
) -> AppResult<Vec<BalanceHold>> {
    let ids: Vec<Uuid> = ids.iter().map(|i| i.as_uuid()).collect();
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{} WHERE h.organization_id = $1 AND h.id = ANY($2) ORDER BY h.requested_at, h.id",
        select_sql()
    )))
    .bind(org.as_uuid())
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let holds = rows.iter().map(hold_row).collect::<AppResult<Vec<_>>>()?;
    with_uses(conn, holds).await
}

async fn must_hold(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CustomerBalanceHoldId,
) -> AppResult<BalanceHold> {
    load_holds(conn, org, &[id])
        .await?
        .pop()
        .ok_or(AppError::NotFound("balance hold"))
}

/// Locks a hold, checks its version and that it is live; returns its status.
async fn lock_live(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CustomerBalanceHoldId,
    expected: i32,
) -> AppResult<HoldStatus> {
    let row = sqlx::query(
        "SELECT status::text AS status, version FROM customer_balance_holds
         WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("balance hold"))?;
    check_version(row.try_get("version").map_err(db)?, expected)?;
    let status: String = row.try_get("status").map_err(db)?;
    let status =
        HoldStatus::parse(&status).ok_or_else(|| AppError::internal("unknown hold status"))?;
    if !status.is_live() {
        return Err(AppError::InvalidState(format!(
            "the hold is {}",
            status.as_str()
        )));
    }
    Ok(status)
}

async fn audit_hold(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &str,
    id: CustomerBalanceHoldId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "customer_balance_hold",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

/// The order's live holds, applied to its newly issued invoice up to what the invoice owes,
/// oldest first; then whatever no longer fits what is left to invoice is released (4.2.4,
/// 4.2.5). Runs in the issuing transaction, after the invoice is marked issued.
pub(crate) async fn apply_on_issue(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    invoice: SalesInvoiceId,
) -> AppResult<()> {
    let org = meta.organization_id;
    let by = user(meta)?;
    let head = sqlx::query(
        "SELECT i.order_id, oi.line_id, oi.balance_due::text AS due_text
         FROM sales_invoices i
         JOIN finance_lines fl ON fl.entry_id = i.entry_id AND fl.customer_id = i.customer_id
         JOIN finance_open_items oi ON oi.line_id = fl.id AND oi.side = 'debit'
         WHERE i.organization_id = $1 AND i.id = $2
         ORDER BY fl.line_no LIMIT 1",
    )
    .bind(org.as_uuid())
    .bind(invoice.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    let Some(head) = head else {
        return Ok(());
    };
    let order: Uuid = head.try_get("order_id").map_err(db)?;
    let debit_line = FinanceLineId::from_uuid(head.try_get("line_id").map_err(db)?);
    let mut due = money_of(&head, "due_text")?;
    let holds = sqlx::query(
        "SELECT id, source_line_id, (amount - applied_amount - released_amount)::text AS left_text
         FROM customer_balance_holds
         WHERE order_id = $1 AND status = 'held'
         ORDER BY requested_at, id FOR UPDATE",
    )
    .bind(order)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for h in &holds {
        if due.is_zero() {
            break;
        }
        let id = CustomerBalanceHoldId::from_uuid(h.try_get("id").map_err(db)?);
        let source = FinanceLineId::from_uuid(h.try_get("source_line_id").map_err(db)?);
        let left = money_of(h, "left_text")?;
        let take = left.min(due);
        // The hold gives the money up first, so the match below is not refused as held.
        sqlx::query(
            "UPDATE customer_balance_holds
             SET applied_amount = applied_amount + $2::numeric,
                 status = CASE WHEN amount - applied_amount - released_amount = $2::numeric
                               THEN 'applied'::customer_balance_hold_status ELSE status END,
                 version = version + 1
             WHERE id = $1",
        )
        .bind(id.as_uuid())
        .bind(take.to_string())
        .execute(&mut *conn)
        .await
        .map_err(hold_refused)?;
        let matched = match_in(
            &mut *conn,
            meta,
            &NewMatch {
                debit_line,
                credit_line: source,
                amount: take,
            },
        )
        .await?;
        sqlx::query(
            "INSERT INTO customer_balance_hold_uses (id, organization_id, hold_id, invoice_id,
                 match_id, amount)
             VALUES ($1, $2, $3, $4, $5, $6::numeric)",
        )
        .bind(Uuid::now_v7())
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(invoice.as_uuid())
        .bind(matched.as_uuid())
        .bind(take.to_string())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
        audit_hold(
            conn,
            meta,
            "customers.balance_hold.applied",
            id,
            None,
            json!({"invoice_id": invoice.as_uuid(), "match_id": matched.as_uuid(),
                   "amount": take.to_string()}),
        )
        .await?;
        due = due.checked_sub(take).unwrap_or(Money::ZERO);
    }
    sqlx::query("SELECT fit_customer_balance_holds($1, $2, $3)")
        .bind(order)
        .bind(by.as_uuid())
        .bind("nothing more of the order is left to invoice")
        .execute(&mut *conn)
        .await
        .map_err(hold_refused)?;
    Ok(())
}

/// Live holds on a payment's credit line, with their orders, for its reversal (4.2.8).
pub(crate) async fn live_on_line(
    conn: &mut PgConnection,
    line: FinanceLineId,
) -> AppResult<Vec<(CustomerBalanceHoldId, String)>> {
    let rows: Vec<(Uuid, i32)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT h.id, o.number FROM customer_balance_holds h
         JOIN sales_orders o ON o.id = h.order_id
         WHERE h.source_line_id = $1 AND h.status IN {LIVE}
         ORDER BY h.requested_at, h.id FOR UPDATE OF h"
    )))
    .bind(line.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .map(|(id, n)| (CustomerBalanceHoldId::from_uuid(id), order_code(n)))
        .collect())
}

/// Gives back what is left of a live hold, in the caller's transaction.
pub(crate) async fn release_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    id: CustomerBalanceHoldId,
    reason: &str,
) -> AppResult<()> {
    let by = user(meta)?;
    let released: Option<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "UPDATE customer_balance_holds
         SET released_amount = amount - applied_amount,
             status = CASE WHEN applied_amount > 0 THEN 'applied'::customer_balance_hold_status
                           ELSE 'released'::customer_balance_hold_status END,
             released_by = $2, released_at = now(), release_reason = $3, version = version + 1
         WHERE id = $1 AND status IN {LIVE}
         RETURNING id"
    )))
    .bind(id.as_uuid())
    .bind(by.as_uuid())
    .bind(reason)
    .fetch_optional(&mut *conn)
    .await
    .map_err(hold_refused)?;
    if released.is_none() {
        return Err(AppError::InvalidState("the hold is finished".into()));
    }
    audit_hold(
        conn,
        meta,
        "customers.balance_hold.released",
        id,
        Some(reason),
        json!({}),
    )
    .await
}

impl BalanceHoldStore for PgDirectory {
    async fn order_context(
        &self,
        org: OrganizationId,
        order: SalesOrderId,
    ) -> AppResult<Option<OrderContext>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT o.id, o.number, o.customer_id, o.site_id, o.status::text AS status,
                    (o.status = 'awaiting_approval' AND o.hold_expires_at <= clock_timestamp())
                        AS hold_over,
                    sales_order_uninvoiced_value(o.organization_id, o.id)::text AS uninvoiced_text,
                    COALESCE((SELECT sum(h.amount - h.applied_amount - h.released_amount)
                              FROM customer_balance_holds h
                              WHERE h.order_id = o.id AND h.status IN {LIVE}), 0)::text
                        AS held_text
             FROM sales_orders o WHERE o.organization_id = $1 AND o.id = $2"
        )))
        .bind(org.as_uuid())
        .bind(order.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        let Some(r) = row else {
            return Ok(None);
        };
        let customer = CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?);
        let today = medina_application::credit_rules::today_in_nairobi();
        Ok(Some(OrderContext {
            order_id: order,
            order_number: r.try_get("number").map_err(db)?,
            customer_id: customer,
            site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
            status: r.try_get("status").map_err(db)?,
            hold_over: r.try_get("hold_over").map_err(db)?,
            uninvoiced: money_of(&r, "uninvoiced_text")?,
            held: money_of(&r, "held_text")?,
            overdue: self.overdue_items(org, customer, today).await?,
        }))
    }

    async fn overdue_items(
        &self,
        org: OrganizationId,
        customer: CustomerId,
        today: Date,
    ) -> AppResult<Vec<OverdueItem>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT oi.line_id, oi.due_date, oi.balance_due::text AS due_text, i.id AS invoice_id,
                    CASE WHEN i.id IS NOT NULL THEN {INVOICE_CODE_SQL}
                         ELSE 'JE-' || e.year || '-' || CASE WHEN e.number < 100000
                              THEN lpad(e.number::text, 5, '0') ELSE e.number::text END
                    END AS document
             FROM finance_open_items oi
             JOIN finance_accounts a ON a.id = oi.account_id AND a.kind = 'receivable'
             JOIN finance_lines l ON l.id = oi.line_id
             JOIN finance_entries e ON e.id = l.entry_id
             LEFT JOIN sales_invoices i ON i.entry_id = e.id AND i.status = 'issued'
             WHERE oi.organization_id = $1 AND oi.customer_id = $2 AND oi.side = 'debit'
               AND oi.balance_due > 0 AND oi.due_date < $3
             ORDER BY oi.due_date, oi.line_id"
        )))
        .bind(org.as_uuid())
        .bind(customer.as_uuid())
        .bind(today)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(OverdueItem {
                    line_id: FinanceLineId::from_uuid(r.try_get("line_id").map_err(db)?),
                    invoice_id: r
                        .try_get::<Option<Uuid>, _>("invoice_id")
                        .map_err(db)?
                        .map(SalesInvoiceId::from_uuid),
                    document: r.try_get("document").map_err(db)?,
                    due_date: r.try_get("due_date").map_err(db)?,
                    balance_due: money_of(r, "due_text")?,
                })
            })
            .collect()
    }

    async fn create_holds(
        &self,
        meta: &CommandMeta,
        holds: &[NewHold],
    ) -> AppResult<Vec<BalanceHold>> {
        const SCOPE: &str = "customers.balance_hold.create";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let ids = match claim::<Vec<CustomerBalanceHoldId>>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(ids) => ids,
            Claim::Fresh => {
                let by = user(meta)?;
                let Some(first) = holds.first() else {
                    return Err(AppError::internal("no holds to make"));
                };
                // One request at a time per order, so two cannot both fit its value.
                sqlx::query(
                    "SELECT 1 FROM sales_orders WHERE organization_id = $1 AND id = $2 FOR UPDATE",
                )
                .bind(org.as_uuid())
                .bind(first.order.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                // Then the credits, in a fixed order, before any insert: a second request for
                // the same money waits here and then sees the first, instead of both taking
                // the foreign key's share lock and deadlocking on the upgrade.
                let mut lines: Vec<Uuid> = holds.iter().map(|h| h.source_line.as_uuid()).collect();
                lines.sort_unstable();
                lines.dedup();
                sqlx::query(
                    "SELECT 1 FROM finance_open_items
                     WHERE organization_id = $1 AND line_id = ANY($2)
                     ORDER BY line_id FOR UPDATE",
                )
                .bind(org.as_uuid())
                .bind(&lines)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                for h in holds {
                    let status = if h.needs_approval() {
                        HoldStatus::AwaitingApproval
                    } else {
                        HoldStatus::Held
                    };
                    sqlx::query(
                        "INSERT INTO customer_balance_holds (id, organization_id, customer_id,
                             order_id, source_line_id, amount, status, receiving_branch_id,
                             selling_branch_id, cross_branch, overdue, request_reason, agreed_by,
                             requested_by)
                         VALUES ($1, $2, $3, $4, $5, $6::numeric,
                                 $7::customer_balance_hold_status, $8, $9, $10, $11, $12, $13, $14)",
                    )
                    .bind(h.id.as_uuid())
                    .bind(org.as_uuid())
                    .bind(h.customer.as_uuid())
                    .bind(h.order.as_uuid())
                    .bind(h.source_line.as_uuid())
                    .bind(h.amount.to_string())
                    .bind(status.as_str())
                    .bind(h.receiving_branch.map(|b| b.as_uuid()))
                    .bind(h.selling_branch.as_uuid())
                    .bind(h.cross_branch)
                    .bind(h.overdue)
                    .bind(h.reason.as_deref())
                    .bind(&h.agreed_by)
                    .bind(by.as_uuid())
                    .execute(&mut *tx)
                    .await
                    .map_err(hold_refused)?;
                    audit_hold(
                        &mut tx,
                        meta,
                        "customers.balance_hold.requested",
                        h.id,
                        h.reason.as_deref(),
                        json!({"order_id": h.order.as_uuid(),
                               "source_line_id": h.source_line.as_uuid(),
                               "amount": h.amount.to_string(), "status": status.as_str(),
                               "cross_branch": h.cross_branch, "overdue": h.overdue,
                               "agreed_by": h.agreed_by}),
                    )
                    .await?;
                }
                let fits: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                    "SELECT COALESCE(sum(amount - applied_amount - released_amount), 0)
                            <= sales_order_uninvoiced_value($1, $2)
                     FROM customer_balance_holds WHERE order_id = $2 AND status IN {LIVE}"
                )))
                .bind(org.as_uuid())
                .bind(first.order.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                if !fits {
                    return Err(AppError::Precondition {
                        code: "HOLD_TOO_LARGE",
                        message: "the holds would be more than the order still has to invoice"
                            .into(),
                    });
                }
                let ids: Vec<CustomerBalanceHoldId> = holds.iter().map(|h| h.id).collect();
                complete(&mut tx, meta, SCOPE, &ids).await?;
                ids
            }
        };
        let out = load_holds(&mut tx, org, &ids).await?;
        tx.commit().await.map_err(hold_refused)?;
        Ok(out)
    }

    async fn approve_hold(
        &self,
        meta: &CommandMeta,
        id: CustomerBalanceHoldId,
        expected_version: i32,
    ) -> AppResult<BalanceHold> {
        const SCOPE: &str = "customers.balance_hold.confirm";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<CustomerBalanceHoldId>(&mut tx, meta, SCOPE).await? {
            let by = user(meta)?;
            let status = lock_live(&mut tx, org, id, expected_version).await?;
            if status != HoldStatus::AwaitingApproval {
                return Err(AppError::InvalidState("the hold is not waiting".into()));
            }
            let own: bool = sqlx::query_scalar(
                "UPDATE customer_balance_holds
                 SET status = 'held', approved_by = $2, approved_at = now(),
                     self_approved = (requested_by = $2), version = version + 1
                 WHERE id = $1 RETURNING self_approved",
            )
            .bind(id.as_uuid())
            .bind(by.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(hold_refused)?;
            audit_hold(
                &mut tx,
                meta,
                "customers.balance_hold.confirmed",
                id,
                None,
                json!({"self_confirmed": own}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let out = must_hold(&mut tx, org, id).await?;
        tx.commit().await.map_err(hold_refused)?;
        Ok(out)
    }

    async fn release_hold(
        &self,
        meta: &CommandMeta,
        id: CustomerBalanceHoldId,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<BalanceHold> {
        const SCOPE: &str = "customers.balance_hold.release";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<CustomerBalanceHoldId>(&mut tx, meta, SCOPE).await? {
            lock_live(&mut tx, org, id, expected_version).await?;
            release_in(&mut tx, meta, id, reason).await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let out = must_hold(&mut tx, org, id).await?;
        tx.commit().await.map_err(hold_refused)?;
        Ok(out)
    }

    async fn get_hold(
        &self,
        org: OrganizationId,
        id: CustomerBalanceHoldId,
    ) -> AppResult<Option<BalanceHold>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        Ok(load_holds(&mut conn, org, &[id]).await?.pop())
    }

    async fn list_holds(
        &self,
        org: OrganizationId,
        filter: &HoldFilter,
    ) -> AppResult<Vec<BalanceHold>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let branches: Option<Vec<Uuid>> = filter
            .branches
            .as_ref()
            .map(|b| b.iter().map(|x| x.as_uuid()).collect());
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} WHERE h.organization_id = $1
               AND ($2::uuid IS NULL OR h.customer_id = $2)
               AND ($3::uuid IS NULL OR h.order_id = $3)
               AND ($4::text IS NULL OR h.status::text = $4)
               AND ($5::uuid[] IS NULL OR h.selling_branch_id = ANY($5)
                    OR h.receiving_branch_id = ANY($5))
               AND ($6::uuid IS NULL OR h.selling_branch_id = $6)
               AND ($7::uuid IS NULL OR h.receiving_branch_id = $7)
               AND ($8::boolean IS NULL OR h.cross_branch = $8)
               AND ($9::boolean IS NULL OR h.self_approved IS NOT DISTINCT FROM $9)
               AND ($10::date IS NULL OR (h.requested_at AT TIME ZONE 'Africa/Nairobi')::date >= $10)
               AND ($11::date IS NULL OR (h.requested_at AT TIME ZONE 'Africa/Nairobi')::date < $11)
             ORDER BY h.requested_at DESC, h.id DESC LIMIT 500",
            select_sql()
        )))
        .bind(org.as_uuid())
        .bind(filter.customer.map(|c| c.as_uuid()))
        .bind(filter.order.map(|o| o.as_uuid()))
        .bind(filter.status.map(HoldStatus::as_str))
        .bind(branches)
        .bind(filter.selling_branch.map(|b| b.as_uuid()))
        .bind(filter.receiving_branch.map(|b| b.as_uuid()))
        .bind(filter.cross_branch)
        .bind(filter.self_approved)
        .bind(filter.from)
        .bind(filter.to)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let holds = rows.iter().map(hold_row).collect::<AppResult<Vec<_>>>()?;
        with_uses(&mut conn, holds).await
    }

    async fn cross_branch_uses(
        &self,
        org: OrganizationId,
        from: Date,
        to: Date,
    ) -> AppResult<Vec<CrossBranchUse>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT h.id, i.invoice_date, h.customer_id, c.name AS customer_name,
                    h.receiving_branch_id, rb.name AS receiving_branch_name, h.selling_branch_id,
                    sb.name AS selling_branch_name,
                    CASE WHEN p.id IS NOT NULL THEN {CODE_SQL}
                         ELSE 'JE-' || e.year || '-' || CASE WHEN e.number < 100000
                              THEN lpad(e.number::text, 5, '0') ELSE e.number::text END
                    END AS source_document,
                    o.number AS order_number, i.id AS invoice_id,
                    {INVOICE_CODE_SQL} AS invoice_code, u.amount::text AS amount_text
             FROM customer_balance_hold_uses u
             JOIN customer_balance_holds h ON h.id = u.hold_id
             JOIN sales_invoices i ON i.id = u.invoice_id
             JOIN customers c ON c.id = h.customer_id
             JOIN sales_orders o ON o.id = h.order_id
             JOIN finance_lines l ON l.id = h.source_line_id
             JOIN finance_entries e ON e.id = l.entry_id
             LEFT JOIN customer_payments p ON e.source_type = 'customer_payment' AND p.id = e.source_id
             LEFT JOIN branches rb ON rb.id = h.receiving_branch_id
             JOIN branches sb ON sb.id = h.selling_branch_id
             WHERE u.organization_id = $1 AND h.cross_branch
               AND i.invoice_date >= $2 AND i.invoice_date < $3
             ORDER BY rb.name NULLS FIRST, sb.name, i.invoice_date, u.id"
        )))
        .bind(org.as_uuid())
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(CrossBranchUse {
                    hold_id: CustomerBalanceHoldId::from_uuid(r.try_get("id").map_err(db)?),
                    used_on: r.try_get("invoice_date").map_err(db)?,
                    customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
                    customer_name: r.try_get("customer_name").map_err(db)?,
                    receiving_branch_id: r
                        .try_get::<Option<Uuid>, _>("receiving_branch_id")
                        .map_err(db)?
                        .map(BranchId::from_uuid),
                    receiving_branch_name: r.try_get("receiving_branch_name").map_err(db)?,
                    selling_branch_id: BranchId::from_uuid(
                        r.try_get("selling_branch_id").map_err(db)?,
                    ),
                    selling_branch_name: r.try_get("selling_branch_name").map_err(db)?,
                    source_document: r.try_get("source_document").map_err(db)?,
                    order_number: r.try_get("order_number").map_err(db)?,
                    invoice_id: SalesInvoiceId::from_uuid(r.try_get("invoice_id").map_err(db)?),
                    invoice_code: r.try_get("invoice_code").map_err(db)?,
                    amount: money_of(r, "amount_text")?,
                })
            })
            .collect()
    }

    async fn invoice_due(
        &self,
        org: OrganizationId,
        invoice: SalesInvoiceId,
    ) -> AppResult<Option<InvoiceDue>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT i.id, {INVOICE_CODE_SQL} AS code, i.customer_id, i.site_id,
                    oi.balance_due::text AS due_text
             FROM sales_invoices i
             JOIN finance_lines fl ON fl.entry_id = i.entry_id AND fl.customer_id = i.customer_id
             JOIN finance_open_items oi ON oi.line_id = fl.id AND oi.side = 'debit'
             WHERE i.organization_id = $1 AND i.id = $2 AND i.status = 'issued'
             ORDER BY fl.line_no LIMIT 1"
        )))
        .bind(org.as_uuid())
        .bind(invoice.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.map(|r| {
            Ok(InvoiceDue {
                invoice,
                code: r.try_get("code").map_err(db)?,
                customer: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
                branch: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
                balance_due: money_of(&r, "due_text")?,
            })
        })
        .transpose()
    }

    async fn use_on_invoice(&self, meta: &CommandMeta, uses: &[InvoiceUse]) -> AppResult<()> {
        const SCOPE: &str = "customers.balance.use_on_invoice";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<()>(&mut tx, meta, SCOPE).await? {
            for u in uses {
                let debit: Uuid = sqlx::query_scalar(
                    "SELECT oi.line_id
                     FROM sales_invoices i
                     JOIN finance_lines fl ON fl.entry_id = i.entry_id
                                          AND fl.customer_id = i.customer_id
                     JOIN finance_open_items oi ON oi.line_id = fl.id AND oi.side = 'debit'
                     WHERE i.organization_id = $1 AND i.id = $2 AND i.status = 'issued'
                     ORDER BY fl.line_no LIMIT 1",
                )
                .bind(org.as_uuid())
                .bind(u.invoice.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or(AppError::NotFound("sales invoice"))?;
                let matched = match_in(
                    &mut tx,
                    meta,
                    &NewMatch {
                        debit_line: FinanceLineId::from_uuid(debit),
                        credit_line: u.source_line,
                        amount: u.amount,
                    },
                )
                .await?;
                audit_meta(
                    &mut tx,
                    meta,
                    AuditEntry {
                        action: "customers.balance.used_on_invoice",
                        object_type: "sales_invoice",
                        object_id: Some(u.invoice.as_uuid()),
                        reason: None,
                        changes: json!({"match_id": matched.as_uuid(),
                                        "source_line_id": u.source_line.as_uuid(),
                                        "amount": u.amount.to_string(),
                                        "agreed_by": u.agreed_by,
                                        "cross_branch": u.cross_branch,
                                        "self_confirmed": u.cross_branch}),
                    },
                )
                .await?;
            }
            complete(&mut tx, meta, SCOPE, &()).await?;
        }
        tx.commit().await.map_err(hold_refused)?;
        Ok(())
    }
}
