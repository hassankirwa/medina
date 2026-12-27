//! Take payment (migration `20261226000014_take_payment`, ADR 0021).

use medina_application::balance_holds::pick_credits;
use medina_application::context::CommandMeta;
use medina_application::ports::balance_holds::NewHold;
use medina_application::ports::payment_checker::CreditLine;
use medina_application::ports::take_payment::{
    PaymentTaking, TakePaymentStore, TakePlan, TakingLine,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerBalanceHoldId, CustomerId, CustomerPaymentId, OrganizationId, SalesOrderId,
    UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::balance_holds::{insert_holds, release_in};
use super::customer_payments::{CODE_SQL, record_in};
use super::finance::{parse_money, user};
use super::payment_checker::{attempt, money_in};
use super::support::{AuditEntry, Claim, audit_meta, check_version, claim, complete, db, peek};

const SELECT: &str = "SELECT t.id, t.reference, t.branch_id, b.name AS branch_name, t.order_id,
        o.number AS order_number, t.customer_id, c.name AS customer_name, t.due::text AS due,
        t.change_given::text AS change_given, t.on_account::text AS on_account, t.status,
        t.taken_by, tu.display_name AS taken_by_name, t.taken_at,
        uu.display_name AS undone_by_name, t.undone_at, t.undo_reason, t.version
     FROM payment_takings t
     JOIN branches b ON b.id = t.branch_id
     JOIN sales_orders o ON o.id = t.order_id
     JOIN customers c ON c.id = t.customer_id
     LEFT JOIN users tu ON tu.id = t.taken_by
     LEFT JOIN users uu ON uu.id = t.undone_by
     WHERE t.organization_id = $1";

fn money(r: &PgRow, column: &str) -> AppResult<Money> {
    parse_money(&r.try_get::<String, _>(column).map_err(db)?)
}

async fn lines_of(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<TakingLine>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT l.line_no, l.method, l.amount::text AS amount, l.held::text AS held,
                l.tendered::text AS tendered, l.payment_id, p.reference,
                CASE WHEN p.id IS NULL THEN NULL ELSE {CODE_SQL} END AS payment_code
         FROM payment_taking_lines l
         LEFT JOIN customer_payments p ON p.id = l.payment_id
         WHERE l.taking_id = $1 ORDER BY l.line_no"
    )))
    .bind(id)
    .fetch_all(conn)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let tendered: Option<String> = r.try_get("tendered").map_err(db)?;
            Ok(TakingLine {
                line_no: r.try_get("line_no").map_err(db)?,
                method: r.try_get("method").map_err(db)?,
                amount: money(r, "amount")?,
                held: money(r, "held")?,
                tendered: tendered.as_deref().map(parse_money).transpose()?,
                payment_id: r
                    .try_get::<Option<Uuid>, _>("payment_id")
                    .map_err(db)?
                    .map(CustomerPaymentId::from_uuid),
                payment_code: r.try_get("payment_code").map_err(db)?,
                reference: r.try_get("reference").map_err(db)?,
            })
        })
        .collect()
}

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    filter: &str,
    id: Uuid,
) -> AppResult<Vec<PaymentTaking>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} AND {filter} ORDER BY t.taken_at DESC, t.id DESC"
    )))
    .bind(org.as_uuid())
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let id: Uuid = r.try_get("id").map_err(db)?;
        out.push(PaymentTaking {
            id,
            reference: r.try_get("reference").map_err(db)?,
            branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
            branch_name: r.try_get("branch_name").map_err(db)?,
            order_id: SalesOrderId::from_uuid(r.try_get("order_id").map_err(db)?),
            order_number: r.try_get("order_number").map_err(db)?,
            customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
            customer_name: r.try_get("customer_name").map_err(db)?,
            due: money(r, "due")?,
            change_given: money(r, "change_given")?,
            on_account: money(r, "on_account")?,
            status: r.try_get("status").map_err(db)?,
            taken_by: UserId::from_uuid(r.try_get("taken_by").map_err(db)?),
            taken_by_name: r.try_get("taken_by_name").map_err(db)?,
            taken_at: r.try_get("taken_at").map_err(db)?,
            undone_by_name: r.try_get("undone_by_name").map_err(db)?,
            undone_at: r.try_get("undone_at").map_err(db)?,
            undo_reason: r.try_get("undo_reason").map_err(db)?,
            version: r.try_get("version").map_err(db)?,
            lines: lines_of(&mut *conn, id).await?,
        });
    }
    Ok(out)
}

async fn one(conn: &mut PgConnection, org: OrganizationId, id: Uuid) -> AppResult<PaymentTaking> {
    load(conn, org, "t.id = $2", id)
        .await?
        .into_iter()
        .next()
        .ok_or(AppError::NotFound("payment receipt"))
}

/// The credit line a payment just recorded left on the customer's account.
fn credit_of(credits: &[CreditLine], payment: CustomerPaymentId) -> AppResult<&CreditLine> {
    credits
        .iter()
        .find(|c| c.payment_id == Some(payment))
        .ok_or_else(|| AppError::internal("a payment taken left no credit"))
}

impl TakePaymentStore for PgDirectory {
    async fn replayed_taking(&self, meta: &CommandMeta) -> AppResult<Option<PaymentTaking>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        peek(&mut conn, meta, "finance.payment.take").await
    }

    async fn take_payment(&self, meta: &CommandMeta, plan: &TakePlan) -> AppResult<PaymentTaking> {
        const SCOPE: &str = "finance.payment.take";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let by = user(meta)?;
        // One step at a time per order: what is due is read under the lock.
        let due: Option<String> = sqlx::query_scalar(
            "SELECT (sales_order_uninvoiced_value(o.organization_id, o.id)
                     - COALESCE((SELECT sum(h.amount - h.applied_amount - h.released_amount)
                                 FROM customer_balance_holds h
                                 WHERE h.order_id = o.id
                                   AND h.status IN ('awaiting_approval', 'held')), 0))::text
             FROM sales_orders o WHERE o.organization_id = $1 AND o.id = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(plan.order.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let due = parse_money(&due.ok_or(AppError::NotFound("sales order"))?)?;
        if due != plan.due {
            return Err(AppError::Precondition {
                code: "ORDER_CHANGED",
                message: format!(
                    "the order now has KES {due} to pay, not KES {}: take payment again",
                    plan.due
                ),
            });
        }
        // Each M-Pesa receipt, still waiting under its lock, is confirmed for the customer.
        for m in &plan.mpesa {
            let status: Option<String> = sqlx::query_scalar(
                "SELECT status FROM payment_receipts
                 WHERE organization_id = $1 AND id = $2 FOR UPDATE",
            )
            .bind(org.as_uuid())
            .bind(m.receipt.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            if status.as_deref() != Some("waiting") {
                return Err(AppError::Precondition {
                    code: "CODE_USED",
                    message: format!("{} was confirmed meanwhile: take payment again", m.code),
                });
            }
            record_in(&mut tx, meta, &m.payment).await?;
            sqlx::query(
                "UPDATE payment_receipts
                 SET status = 'confirmed', customer_id = $3, payment_id = $4,
                     confirmed_by = $5, confirmed_at = now()
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(m.receipt.as_uuid())
            .bind(plan.customer.as_uuid())
            .bind(m.payment.id.as_uuid())
            .bind(by.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            attempt(&mut tx, meta, plan.branch, Some(&m.code), "confirmed").await?;
        }
        if let Some(c) = &plan.cash {
            record_in(&mut tx, meta, &c.payment).await?;
        }

        // The holds: the balance from the branch's own older money, then each new payment.
        let credits = money_in(&mut tx, org, plan.customer).await?.credits;
        let new_payments: Vec<CustomerPaymentId> = plan
            .mpesa
            .iter()
            .map(|m| m.payment.id)
            .chain(plan.cash.iter().map(|c| c.payment.id))
            .collect();
        let mut holds = Vec::new();
        let hold = |line: &CreditLine, amount: Money| NewHold {
            id: CustomerBalanceHoldId::new(),
            customer: plan.customer,
            order: plan.order,
            source_line: line.line_id,
            amount,
            receiving_branch: line.branch_id,
            selling_branch: plan.branch,
            cross_branch: false,
            overdue: false,
            reason: None,
            agreed_by: "Paid at the counter".into(),
        };
        if !plan.balance.is_zero() {
            let older: Vec<CreditLine> = credits
                .iter()
                .filter(|c| {
                    c.branch_id == Some(plan.branch)
                        && c.payment_id.is_none_or(|p| !new_payments.contains(&p))
                })
                .cloned()
                .collect();
            let picked =
                pick_credits(&older, plan.balance, plan.branch, None).ok_or_else(|| {
                    AppError::Precondition {
                        code: "NOT_ENOUGH_BALANCE",
                        message: format!(
                            "the customer has less than KES {} confirmed and free at this branch",
                            plan.balance
                        ),
                    }
                })?;
            holds.extend(picked.iter().map(|(c, take)| hold(c, *take)));
        }
        let mut payments: Vec<(CustomerPaymentId, Money)> =
            plan.mpesa.iter().map(|m| (m.payment.id, m.held)).collect();
        payments.extend(plan.cash.iter().map(|c| (c.payment.id, c.held)));
        for (payment, held) in &payments {
            if !held.is_zero() {
                holds.push(hold(credit_of(&credits, *payment)?, *held));
            }
        }
        if !holds.is_empty() {
            insert_holds(&mut tx, meta, &holds).await?;
        }

        // The receipt.
        let code: String =
            sqlx::query_scalar("SELECT code FROM branches WHERE organization_id = $1 AND id = $2")
                .bind(org.as_uuid())
                .bind(plan.branch.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
        let number: i32 = sqlx::query_scalar(
            "INSERT INTO payment_taking_numbers AS n (organization_id, branch_id, last_number)
             VALUES ($1, $2, 1)
             ON CONFLICT (organization_id, branch_id) DO UPDATE SET last_number = n.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .bind(plan.branch.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let reference = format!("PT-{code}-{number:06}");
        sqlx::query(
            "INSERT INTO payment_takings (id, organization_id, branch_id, number, reference,
                 order_id, customer_id, due, change_given, on_account, taken_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8::numeric, $9::numeric, $10::numeric, $11)",
        )
        .bind(plan.id)
        .bind(org.as_uuid())
        .bind(plan.branch.as_uuid())
        .bind(number)
        .bind(&reference)
        .bind(plan.order.as_uuid())
        .bind(plan.customer.as_uuid())
        .bind(plan.due.to_string())
        .bind(plan.change_given.to_string())
        .bind(plan.on_account.to_string())
        .bind(by.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let mut line_no: i16 = 0;
        let mut add_line = async |tx: &mut PgConnection,
                                  method: &str,
                                  amount: Money,
                                  held: Money,
                                  tendered: Option<Money>,
                                  payment: Option<CustomerPaymentId>,
                                  receipt: Option<Uuid>|
               -> AppResult<()> {
            line_no += 1;
            sqlx::query(
                "INSERT INTO payment_taking_lines (taking_id, line_no, organization_id, method,
                     amount, held, tendered, payment_id, receipt_id)
                 VALUES ($1, $2, $3, $4, $5::numeric, $6::numeric, $7::numeric, $8, $9)",
            )
            .bind(plan.id)
            .bind(line_no)
            .bind(org.as_uuid())
            .bind(method)
            .bind(amount.to_string())
            .bind(held.to_string())
            .bind(tendered.map(|t| t.to_string()))
            .bind(payment.map(|p| p.as_uuid()))
            .bind(receipt)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            Ok(())
        };
        if !plan.balance.is_zero() {
            add_line(
                &mut tx,
                "balance",
                plan.balance,
                plan.balance,
                None,
                None,
                None,
            )
            .await?;
        }
        for m in &plan.mpesa {
            add_line(
                &mut tx,
                "mpesa",
                m.payment.amount,
                m.held,
                None,
                Some(m.payment.id),
                Some(m.receipt.as_uuid()),
            )
            .await?;
        }
        if let Some(c) = &plan.cash {
            add_line(
                &mut tx,
                "cash",
                c.payment.amount,
                c.held,
                Some(c.tendered),
                Some(c.payment.id),
                None,
            )
            .await?;
        }
        for h in &holds {
            sqlx::query("INSERT INTO payment_taking_holds (taking_id, hold_id) VALUES ($1, $2)")
                .bind(plan.id)
                .bind(h.id.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "finance.payment.take",
                object_type: "sales_order",
                object_id: Some(plan.order.as_uuid()),
                reason: None,
                changes: json!({
                    "taking_id": plan.id, "reference": reference, "due": plan.due.to_string(),
                    "balance": plan.balance.to_string(),
                    "mpesa": plan.mpesa.iter().map(|m| json!({
                        "code": m.code, "amount": m.payment.amount.to_string(),
                        "held": m.held.to_string()})).collect::<Vec<_>>(),
                    "cash": plan.cash.as_ref().map(|c| json!({
                        "tendered": c.tendered.to_string(),
                        "recorded": c.payment.amount.to_string(), "held": c.held.to_string()})),
                    "change_given": plan.change_given.to_string(),
                    "on_account": plan.on_account.to_string(),
                }),
            },
        )
        .await?;
        let out = one(&mut tx, org, plan.id).await?;
        complete(&mut tx, meta, SCOPE, &out).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn get_taking(&self, org: OrganizationId, id: Uuid) -> AppResult<Option<PaymentTaking>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        Ok(load(&mut conn, org, "t.id = $2", id)
            .await?
            .into_iter()
            .next())
    }

    async fn takings_for_order(
        &self,
        org: OrganizationId,
        order: SalesOrderId,
    ) -> AppResult<Vec<PaymentTaking>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, org, "t.order_id = $2", order.as_uuid()).await
    }

    async fn undo_taking(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<PaymentTaking> {
        const SCOPE: &str = "finance.payment.undo";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let by = user(meta)?;
        let found: Option<(i32, String, Uuid)> = sqlx::query_as(
            "SELECT version, status, order_id FROM payment_takings
             WHERE organization_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let (version, status, order) = found.ok_or(AppError::NotFound("payment receipt"))?;
        check_version(version, expected_version)?;
        if status != "taken" {
            return Err(AppError::InvalidState(
                "the receipt is already undone".into(),
            ));
        }
        let handed: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sales_deliveries
                            WHERE organization_id = $1 AND order_id = $2)",
        )
        .bind(org.as_uuid())
        .bind(order)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if handed {
            return Err(AppError::Precondition {
                code: "HANDED_OVER",
                message: "goods of this order have left: the payment stays".into(),
            });
        }
        let live: Vec<Uuid> = sqlx::query_scalar(
            "SELECT h.id FROM payment_taking_holds t
             JOIN customer_balance_holds h ON h.id = t.hold_id
             WHERE t.taking_id = $1 AND h.status IN ('awaiting_approval', 'held')
             ORDER BY h.id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        for h in live {
            release_in(&mut tx, meta, CustomerBalanceHoldId::from_uuid(h), reason).await?;
        }
        sqlx::query(
            "UPDATE payment_takings SET status = 'undone', undone_by = $3, undone_at = now(),
                 undo_reason = $4, version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id)
        .bind(by.as_uuid())
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "finance.payment.undo",
                object_type: "sales_order",
                object_id: Some(order),
                reason: Some(reason),
                changes: json!({"taking_id": id}),
            },
        )
        .await?;
        let out = one(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &out).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }
}
