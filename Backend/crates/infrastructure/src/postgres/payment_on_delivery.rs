//! Payment on delivery (migration `20261226000015_payment_on_delivery`, ADR 0021): the
//! hand-over and delivery gates for customers on cash terms, payment releases, the driver's
//! collections and run page, the waiting payments list and finance's same-day lists.

use medina_application::context::CommandMeta;
use medina_application::ports::payment_on_delivery::{
    Candidate, Collected, DriverRun, DriverStop, OrderPayment, PaymentOnDeliveryStore,
    PaymentRelease, ReleaseKind, RunCash, StopCash, ToInvoice, WaitingPayment,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerId, DeliveryRunId, OrganizationId, PaymentReceiptId, SalesOrderId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::delivery::run_code;
use super::finance::{parse_money, user};
use super::support::{AuditEntry, UNIQUE_VIOLATION, audit_meta, constraint, db};

pub(super) const DUE_SQL: &str = "GREATEST(sales_order_uninvoiced_value(o.organization_id, o.id)
        - COALESCE((SELECT sum(h.amount - h.applied_amount - h.released_amount)
                    FROM customer_balance_holds h
                    WHERE h.order_id = o.id AND h.status IN ('awaiting_approval', 'held')), 0),
        0)";

fn money(r: &PgRow, column: &str) -> AppResult<Money> {
    parse_money(&r.try_get::<String, _>(column).map_err(db)?)
}

/// One order's payment, read in the caller's transaction.
pub(crate) async fn order_payment_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    order: SalesOrderId,
) -> AppResult<Option<OrderPayment>> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT o.id, o.number, o.site_id, o.status::text AS status, o.customer_id,
                c.name AS customer_name, c.code AS customer_code,
                (c.payment_terms = 'cash') AS cash_terms, {DUE_SQL}::text AS due,
                ARRAY(SELECT r.kind FROM order_payment_releases r WHERE r.order_id = o.id)
                    AS releases
         FROM sales_orders o JOIN customers c ON c.id = o.customer_id
         WHERE o.organization_id = $1 AND o.id = $2"
    )))
    .bind(org.as_uuid())
    .bind(order.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)?;
    let Some(r) = row else {
        return Ok(None);
    };
    let releases: Vec<String> = r.try_get("releases").map_err(db)?;
    Ok(Some(OrderPayment {
        order_id: order,
        order_number: r.try_get("number").map_err(db)?,
        site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
        status: r.try_get("status").map_err(db)?,
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        customer_name: r.try_get("customer_name").map_err(db)?,
        customer_code: r.try_get("customer_code").map_err(db)?,
        cash_terms: r.try_get("cash_terms").map_err(db)?,
        due: money(&r, "due")?,
        releases: releases
            .iter()
            .filter_map(|k| ReleaseKind::parse(k))
            .collect(),
    }))
}

fn not_paid(p: &OrderPayment, what: &str) -> AppError {
    AppError::Precondition {
        code: "NOT_PAID",
        message: format!(
            "{} pays before goods are handed over: KES {} still to pay. {what}",
            p.customer_name, p.due
        ),
    }
}

/// The counter's gate (plan section 6): a customer on cash terms has paid, or the head of
/// branch let the goods go early. Called inside the hand-over's transaction, after the
/// order is locked, so no route hands over unpaid goods.
pub(crate) async fn require_paid_for_hand_over(
    conn: &mut PgConnection,
    org: OrganizationId,
    order: SalesOrderId,
) -> AppResult<()> {
    let p = order_payment_in(conn, org, order)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    if !p.cash_terms || p.due.is_zero() || p.releases.contains(&ReleaseKind::HandOverEarly) {
        return Ok(());
    }
    Err(not_paid(
        &p,
        "Take payment first, or the head of branch lets it go early with a reason.",
    ))
}

/// The delivery gate: keeps what the driver collected and refuses a delivered stop of a
/// customer on cash terms unless paid, collected by the driver, or released on credit.
pub(crate) async fn check_delivery_payment(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    run: DeliveryRunId,
    stop: Uuid,
    order: SalesOrderId,
    delivered: bool,
    collected: Option<&Collected>,
) -> AppResult<()> {
    let org = meta.organization_id;
    let p = order_payment_in(&mut *conn, org, order)
        .await?
        .ok_or(AppError::NotFound("sales order"))?;
    let expected = if p.cash_terms { p.due } else { Money::ZERO };
    if let Some(c) = collected {
        sqlx::query(
            "INSERT INTO delivery_stop_collections (stop_id, organization_id, run_id, order_id,
                 method, amount, expected, code, recorded_by)
             VALUES ($1, $2, $3, $4, $5, $6::numeric, $7::numeric, $8, $9)",
        )
        .bind(stop)
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .bind(order.as_uuid())
        .bind(&c.method)
        .bind(c.amount.to_string())
        .bind(expected.to_string())
        .bind(c.code.as_deref())
        .bind(user(meta)?.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    if !delivered
        || !p.cash_terms
        || p.due.is_zero()
        || p.releases.contains(&ReleaseKind::DeliverOnCredit)
    {
        return Ok(());
    }
    // The driver's collection is the payment; less than due shows as a shortage on the run.
    if collected.is_some_and(|c| !c.amount.is_zero()) {
        return Ok(());
    }
    Err(not_paid(
        &p,
        "Record what the driver collected, confirm the payment in Payments waiting, or the \
         head of branch allows delivery on credit before the driver leaves.",
    ))
}

const RELEASE_SELECT: &str = "SELECT r.id, r.order_id, o.number AS order_number,
        c.name AS customer_name, o.site_id, b.name AS branch_name, r.kind, r.reason,
        u.display_name AS released_by_name, r.released_at
     FROM order_payment_releases r
     JOIN sales_orders o ON o.id = r.order_id
     JOIN customers c ON c.id = o.customer_id
     JOIN branches b ON b.id = o.site_id
     LEFT JOIN users u ON u.id = r.released_by
     WHERE r.organization_id = $1";

fn release_row(r: &PgRow) -> AppResult<PaymentRelease> {
    let kind: String = r.try_get("kind").map_err(db)?;
    Ok(PaymentRelease {
        id: r.try_get("id").map_err(db)?,
        order_id: SalesOrderId::from_uuid(r.try_get("order_id").map_err(db)?),
        order_number: r.try_get("order_number").map_err(db)?,
        customer_name: r.try_get("customer_name").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        kind: ReleaseKind::parse(&kind)
            .ok_or_else(|| AppError::internal(format!("unknown release {kind}")))?,
        reason: r.try_get("reason").map_err(db)?,
        released_by_name: r.try_get("released_by_name").map_err(db)?,
        released_at: r.try_get("released_at").map_err(db)?,
    })
}

async fn run_cash_rows(
    conn: &mut PgConnection,
    org: OrganizationId,
    filter: &str,
    bind_day: Option<Date>,
    run: Option<Uuid>,
    branches: Option<Vec<Uuid>>,
) -> AppResult<Vec<RunCash>> {
    let runs = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT r.id, r.number, r.run_date, b.name AS branch_name, r.driver,
                r.status::text AS status
         FROM delivery_runs r JOIN branches b ON b.id = r.site_id
         WHERE r.organization_id = $1 AND {filter}
           AND ($4::uuid[] IS NULL OR r.site_id = ANY($4))
         ORDER BY r.number"
    )))
    .bind(org.as_uuid())
    .bind(bind_day)
    .bind(run)
    .bind(branches)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut out = Vec::with_capacity(runs.len());
    for r in &runs {
        let id: Uuid = r.try_get("id").map_err(db)?;
        let rows = sqlx::query(
            "SELECT s.stop_no, o.number AS order_number, c.name AS customer_name, k.method,
                    k.expected::text AS expected, k.amount::text AS amount, k.code
             FROM delivery_stop_collections k
             JOIN delivery_run_stops s ON s.id = k.stop_id
             JOIN sales_orders o ON o.id = k.order_id
             JOIN customers c ON c.id = o.customer_id
             WHERE k.run_id = $1 ORDER BY s.stop_no",
        )
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut stops = Vec::with_capacity(rows.len());
        let (mut expected, mut cash, mut mpesa) = (Money::ZERO, Money::ZERO, Money::ZERO);
        let overflow = || AppError::internal("run cash overflow");
        for k in &rows {
            let s = StopCash {
                stop_no: k.try_get("stop_no").map_err(db)?,
                order_number: k.try_get("order_number").map_err(db)?,
                customer_name: k.try_get("customer_name").map_err(db)?,
                method: k.try_get("method").map_err(db)?,
                expected: money(k, "expected")?,
                amount: money(k, "amount")?,
                code: k.try_get("code").map_err(db)?,
            };
            expected = expected.checked_add(s.expected).ok_or_else(overflow)?;
            let total = if s.method == "cash" {
                &mut cash
            } else {
                &mut mpesa
            };
            *total = total.checked_add(s.amount).ok_or_else(overflow)?;
            stops.push(s);
        }
        let number: i32 = r.try_get("number").map_err(db)?;
        out.push(RunCash {
            run_id: DeliveryRunId::from_uuid(id),
            run_code: run_code(number),
            run_date: r.try_get("run_date").map_err(db)?,
            branch_name: r.try_get("branch_name").map_err(db)?,
            driver: r.try_get("driver").map_err(db)?,
            status: r.try_get("status").map_err(db)?,
            difference: cash.as_decimal() + mpesa.as_decimal() - expected.as_decimal(),
            expected,
            collected_cash: cash,
            collected_mpesa: mpesa,
            stops,
        });
    }
    Ok(out)
}

impl PaymentOnDeliveryStore for PgDirectory {
    async fn order_payment(
        &self,
        org: OrganizationId,
        order: SalesOrderId,
    ) -> AppResult<Option<OrderPayment>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        order_payment_in(&mut conn, org, order).await
    }

    async fn on_dispatched_run(&self, org: OrganizationId, order: SalesOrderId) -> AppResult<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM delivery_run_stops s
                            JOIN delivery_runs r ON r.id = s.run_id
                            WHERE s.organization_id = $1 AND s.order_id = $2
                              AND r.status <> 'planned')",
        )
        .bind(org.as_uuid())
        .bind(order.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    async fn release(
        &self,
        meta: &CommandMeta,
        order: SalesOrderId,
        kind: ReleaseKind,
        reason: &str,
    ) -> AppResult<PaymentRelease> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO order_payment_releases (id, organization_id, order_id, kind, reason,
                 released_by)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(org.as_uuid())
        .bind(order.as_uuid())
        .bind(kind.as_str())
        .bind(reason)
        .bind(user(meta)?.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
                code: "RELEASED",
                message: "the order is already released this way".into(),
            },
            _ => db(e),
        })?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "sales.payment_release.create",
                object_type: "sales_order",
                object_id: Some(order.as_uuid()),
                reason: Some(reason),
                changes: json!({"release_id": id, "kind": kind.as_str()}),
            },
        )
        .await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{RELEASE_SELECT} AND r.id = $2"
        )))
        .bind(org.as_uuid())
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let out = release_row(&row)?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn releases_on(
        &self,
        org: OrganizationId,
        day: Date,
        branches: Option<Vec<BranchId>>,
    ) -> AppResult<Vec<PaymentRelease>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{RELEASE_SELECT} AND (r.released_at AT TIME ZONE b.timezone)::date = $2
               AND ($3::uuid[] IS NULL OR o.site_id = ANY($3))
             ORDER BY r.released_at"
        )))
        .bind(org.as_uuid())
        .bind(day)
        .bind(branches.map(|b| b.iter().map(|x| x.as_uuid()).collect::<Vec<_>>()))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(release_row).collect()
    }

    async fn waiting_payments(
        &self,
        org: OrganizationId,
        branches: Option<Vec<BranchId>>,
    ) -> AppResult<Vec<WaitingPayment>> {
        let branches: Option<Vec<Uuid>> = branches.map(|b| b.iter().map(|x| x.as_uuid()).collect());
        let (repeat, escalate): (i16, i16) = sqlx::query_as(
            "SELECT payments_alert_repeat_minutes, payments_escalate_minutes
             FROM organization_compliance WHERE organization_id = $1",
        )
        .bind(org.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .unwrap_or((2, 5));
        let receipts = sqlx::query(
            "SELECT r.id, r.branch_id, b.name AS branch_name, r.amount::text AS amount,
                    r.payer_name, r.received_at,
                    floor(extract(epoch FROM now() - r.received_at) / 60)::bigint AS minutes
             FROM payment_receipts r JOIN branches b ON b.id = r.branch_id
             WHERE r.organization_id = $1 AND r.status = 'waiting'
               AND ($2::uuid[] IS NULL OR r.branch_id = ANY($2))
             ORDER BY r.received_at, r.id",
        )
        .bind(org.as_uuid())
        .bind(&branches)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let orders = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT o.id, o.number, o.site_id, c.name AS customer_name, {DUE_SQL}::text AS due
             FROM sales_orders o JOIN customers c ON c.id = o.customer_id
             WHERE o.organization_id = $1 AND c.payment_terms = 'cash'
               AND o.status NOT IN ('draft', 'cancelled')
               AND ($2::uuid[] IS NULL OR o.site_id = ANY($2))
               AND {DUE_SQL} > 0
             ORDER BY o.number DESC LIMIT 500"
        )))
        .bind(org.as_uuid())
        .bind(&branches)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut open = Vec::with_capacity(orders.len());
        for o in &orders {
            open.push((
                BranchId::from_uuid(o.try_get("site_id").map_err(db)?),
                SalesOrderId::from_uuid(o.try_get("id").map_err(db)?),
                o.try_get::<i32, _>("number").map_err(db)?,
                o.try_get::<String, _>("customer_name").map_err(db)?,
                money(o, "due")?,
            ));
        }
        let mut out = Vec::with_capacity(receipts.len());
        for r in &receipts {
            let branch = BranchId::from_uuid(r.try_get("branch_id").map_err(db)?);
            let amount = money(r, "amount")?;
            let minutes: i64 = r.try_get("minutes").map_err(db)?;
            let mut candidates: Vec<Candidate> = open
                .iter()
                .filter(|o| o.0 == branch)
                .map(|o| Candidate {
                    order_id: o.1,
                    order_number: o.2,
                    customer_name: o.3.clone(),
                    due: o.4,
                    exact: o.4 == amount,
                })
                .collect();
            candidates.sort_by_key(|c| !c.exact);
            candidates.truncate(20);
            out.push(WaitingPayment {
                receipt_id: PaymentReceiptId::from_uuid(r.try_get("id").map_err(db)?),
                branch_id: branch,
                branch_name: r.try_get("branch_name").map_err(db)?,
                amount,
                payer_name: r.try_get("payer_name").map_err(db)?,
                received_at: r.try_get("received_at").map_err(db)?,
                minutes_waiting: minutes,
                alert: if minutes >= i64::from(escalate) {
                    "escalated"
                } else if minutes >= i64::from(repeat) {
                    "repeat"
                } else {
                    "new"
                },
                candidates,
            });
        }
        Ok(out)
    }

    async fn create_driver_link(
        &self,
        meta: &CommandMeta,
        run: DeliveryRunId,
        token_hash: &str,
    ) -> AppResult<()> {
        let org = meta.organization_id;
        let by = user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status::text FROM delivery_runs
             WHERE organization_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        match status.as_deref() {
            None => return Err(AppError::NotFound("delivery run")),
            Some("planned" | "dispatched") => {}
            Some(s) => {
                return Err(AppError::InvalidState(format!(
                    "the run is {s}: a driver's link is for a run still to finish"
                )));
            }
        }
        sqlx::query(
            "UPDATE delivery_run_links SET cancelled_by = $3, cancelled_at = now()
             WHERE organization_id = $1 AND run_id = $2 AND cancelled_at IS NULL",
        )
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .bind(by.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO delivery_run_links (id, organization_id, run_id, token_hash, created_by)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id)
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .bind(token_hash)
        .bind(by.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "delivery.driver_link.create",
                object_type: "delivery_run",
                object_id: Some(run.as_uuid()),
                reason: None,
                changes: json!({"link_id": id}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(())
    }

    async fn cancel_driver_link(&self, meta: &CommandMeta, run: DeliveryRunId) -> AppResult<()> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let cancelled: Option<Uuid> = sqlx::query_scalar(
            "UPDATE delivery_run_links SET cancelled_by = $3, cancelled_at = now()
             WHERE organization_id = $1 AND run_id = $2 AND cancelled_at IS NULL
             RETURNING id",
        )
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .bind(user(meta)?.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let Some(id) = cancelled else {
            return Err(AppError::NotFound("driver link"));
        };
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "delivery.driver_link.cancel",
                object_type: "delivery_run",
                object_id: Some(run.as_uuid()),
                reason: None,
                changes: json!({"link_id": id}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(())
    }

    async fn driver_run(&self, token_hash: &str) -> AppResult<Option<DriverRun>> {
        let run = sqlx::query(
            "SELECT r.id, r.organization_id, r.number, r.run_date, b.name AS branch_name,
                    r.vehicle, r.driver, r.status::text AS status
             FROM delivery_run_links l
             JOIN delivery_runs r ON r.id = l.run_id
             JOIN branches b ON b.id = r.site_id
             WHERE l.token_hash = $1 AND l.cancelled_at IS NULL
               AND r.status IN ('planned', 'dispatched')",
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        let Some(run) = run else {
            return Ok(None);
        };
        let id: Uuid = run.try_get("id").map_err(db)?;
        let stops = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT s.stop_no, s.status::text AS status, o.number AS order_number,
                    COALESCE(c.name, tb.name) AS customer_name, o.delivery_address,
                    (c.payment_terms = 'cash') AS cash_terms,
                    CASE WHEN o.id IS NULL THEN NULL ELSE {DUE_SQL}::text END AS due,
                    EXISTS (SELECT 1 FROM order_payment_releases x
                            WHERE x.order_id = o.id AND x.kind = 'deliver_on_credit')
                        AS on_credit
             FROM delivery_run_stops s
             LEFT JOIN sales_orders o ON o.id = s.order_id
             LEFT JOIN customers c ON c.id = o.customer_id
             LEFT JOIN transfers t ON t.id = s.transfer_id
             LEFT JOIN branches tb ON tb.id = t.to_branch_id
             WHERE s.run_id = $1 ORDER BY s.stop_no"
        )))
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut out = Vec::with_capacity(stops.len());
        for s in &stops {
            let due: Option<String> = s.try_get("due").map_err(db)?;
            let due = due.as_deref().map(parse_money).transpose()?;
            let cash: Option<bool> = s.try_get("cash_terms").map_err(db)?;
            let on_credit: bool = s.try_get("on_credit").map_err(db)?;
            let (payment, to_collect) = match (cash, due) {
                (Some(true), Some(d)) if d.is_zero() => ("paid", None),
                (Some(true), Some(_)) if on_credit => ("on_credit", None),
                (Some(true), Some(d)) => ("collect", Some(d)),
                _ => ("account", None),
            };
            out.push(DriverStop {
                stop_no: s.try_get("stop_no").map_err(db)?,
                customer_name: s
                    .try_get::<Option<String>, _>("customer_name")
                    .map_err(db)?
                    .unwrap_or_default(),
                address: s.try_get("delivery_address").map_err(db)?,
                order_number: s.try_get("order_number").map_err(db)?,
                status: s.try_get("status").map_err(db)?,
                payment,
                to_collect,
            });
        }
        let number: i32 = run.try_get("number").map_err(db)?;
        Ok(Some(DriverRun {
            run_code: run_code(number),
            run_date: run.try_get("run_date").map_err(db)?,
            branch_name: run.try_get("branch_name").map_err(db)?,
            vehicle: run.try_get("vehicle").map_err(db)?,
            driver: run.try_get("driver").map_err(db)?,
            status: run.try_get("status").map_err(db)?,
            stops: out,
        }))
    }

    async fn run_cash(
        &self,
        org: OrganizationId,
        run: DeliveryRunId,
    ) -> AppResult<Option<RunCash>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        Ok(run_cash_rows(
            &mut conn,
            org,
            "r.id = $3 AND $2::date IS NULL",
            None,
            Some(run.as_uuid()),
            None,
        )
        .await?
        .into_iter()
        .next())
    }

    async fn runs_cash_on(
        &self,
        org: OrganizationId,
        day: Date,
        branches: Option<Vec<BranchId>>,
    ) -> AppResult<Vec<RunCash>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        run_cash_rows(
            &mut conn,
            org,
            "(r.dispatched_at AT TIME ZONE b.timezone)::date = $2 AND $3::uuid IS NULL",
            Some(day),
            None,
            branches.map(|b| b.iter().map(|x| x.as_uuid()).collect()),
        )
        .await
    }

    async fn to_invoice_on(&self, org: OrganizationId, day: Date) -> AppResult<Vec<ToInvoice>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT o.id, o.number, b.name AS branch_name, c.name AS customer_name,
                    sales_order_uninvoiced_value(o.organization_id, o.id)::text AS uninvoiced,
                    max(d.delivered_on) AS delivered_on
             FROM sales_deliveries d
             JOIN sales_orders o ON o.id = d.order_id
             JOIN customers c ON c.id = o.customer_id
             JOIN branches b ON b.id = o.site_id
             WHERE d.organization_id = $1 AND d.delivered_on = $2
               AND sales_order_uninvoiced_value(o.organization_id, o.id) > 0
               AND {DUE_SQL} = 0
             GROUP BY o.id, o.number, b.name, c.name
             ORDER BY o.number"
        )))
        .bind(org.as_uuid())
        .bind(day)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(ToInvoice {
                    order_id: SalesOrderId::from_uuid(r.try_get("id").map_err(db)?),
                    order_number: r.try_get("number").map_err(db)?,
                    branch_name: r.try_get("branch_name").map_err(db)?,
                    customer_name: r.try_get("customer_name").map_err(db)?,
                    uninvoiced: money(r, "uninvoiced")?,
                    delivered_on: r.try_get("delivered_on").map_err(db)?,
                })
            })
            .collect()
    }
}
