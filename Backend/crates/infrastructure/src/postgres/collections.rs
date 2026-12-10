//! Collections store (plan `finance` phase 8.5, 8.6): the worklist, assignments, promises to
//! pay, append-only notes, and the credit profile's reads. Each command is one transaction:
//! claim the idempotency key, lock, write, audit, store the result.

use medina_application::context::CommandMeta;
use medina_application::ports::collections::{
    CollectionNote, CollectionsStore, Collector, LastPayment, NewNote, NewPromise, OldestOverdue,
    PaymentBehaviour, Promise, StatusChange, StoredRuleState, WorklistFilter, WorklistPage,
    WorklistRow,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::collections::{PromiseStatus, promise_status};
use medina_domain::finance::credit_control::Finding;
use medina_domain::finance::entry::document_code;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CallId, CollectionNoteId, CustomerId, OrganizationId, PaymentPromiseId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::finance::parse_money;
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, constraint, db};

/// A promise's columns; `$AS_OF` is the day it is read.
fn promise_columns(as_of: &str) -> String {
    format!(
        "p.id, p.customer_id, p.amount::text AS amount, p.promised_on, p.due_on,
         payment_promise_paid(p.organization_id, p.customer_id, p.created_at,
                              LEAST(p.due_on, {as_of}))::text AS paid,
         p.superseded_at IS NOT NULL AS superseded, p.call_id, p.note, p.created_by,
         p.created_at, p.broken_at"
    )
}

/// The status of a promise in SQL, as [`promise_status`] works it out; `paid` and `as_of`
/// are expressions.
fn status_sql(paid: &str, as_of: &str) -> String {
    format!(
        "CASE WHEN p.superseded_at IS NOT NULL THEN 'superseded'
              WHEN {paid} >= p.amount THEN 'kept'
              WHEN p.due_on >= {as_of} THEN 'open'
              WHEN {paid} > 0 THEN 'partly_kept'
              ELSE 'broken' END"
    )
}

fn promise_row(r: &PgRow, as_of: Date) -> AppResult<Promise> {
    let amount = parse_money(&r.try_get::<String, _>("amount").map_err(db)?)?;
    let paid = parse_money(&r.try_get::<String, _>("paid").map_err(db)?)?;
    let due_on: Date = r.try_get("due_on").map_err(db)?;
    let superseded: bool = r.try_get("superseded").map_err(db)?;
    Ok(Promise {
        id: PaymentPromiseId::from_uuid(r.try_get("id").map_err(db)?),
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        amount,
        promised_on: r.try_get("promised_on").map_err(db)?,
        due_on,
        paid,
        status: promise_status(
            amount.as_decimal(),
            paid.as_decimal(),
            due_on,
            as_of,
            superseded,
        ),
        call_id: r
            .try_get::<Option<Uuid>, _>("call_id")
            .map_err(db)?
            .map(CallId::from_uuid),
        note: r.try_get("note").map_err(db)?,
        created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
        created_at: r.try_get("created_at").map_err(db)?,
        broken_at: r.try_get("broken_at").map_err(db)?,
    })
}

fn note_row(r: &PgRow) -> AppResult<CollectionNote> {
    Ok(CollectionNote {
        id: CollectionNoteId::from_uuid(r.try_get("id").map_err(db)?),
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        body: r.try_get("body").map_err(db)?,
        suggests_write_off: r.try_get("suggests_write_off").map_err(db)?,
        call_id: r
            .try_get::<Option<Uuid>, _>("call_id")
            .map_err(db)?
            .map(CallId::from_uuid),
        created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
        created_at: r.try_get("created_at").map_err(db)?,
    })
}

async fn load_promise(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PaymentPromiseId,
    as_of: Date,
) -> AppResult<Promise> {
    let sql = format!(
        "SELECT {} FROM payment_promises p WHERE p.organization_id = $1 AND p.id = $2",
        promise_columns("$3::date")
    );
    let r = sqlx::query(AssertSqlSafe(sql))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(as_of)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    promise_row(&r, as_of)
}

fn findings(r: &PgRow, column: &str) -> AppResult<Vec<Finding>> {
    let v: serde_json::Value = r.try_get(column).map_err(db)?;
    serde_json::from_value(v)
        .map_err(|e| AppError::internal(format!("stored rule findings are invalid: {e}")))
}

impl CollectionsStore for PgDirectory {
    async fn collectors(&self, organization: OrganizationId) -> AppResult<Vec<Collector>> {
        let rows = sqlx::query(
            "SELECT DISTINCT u.id, u.display_name
             FROM memberships m
             JOIN users u ON u.id = m.user_id
             JOIN membership_roles r ON r.membership_id = m.id
             JOIN role_permissions rp ON rp.role_code = r.role_code
             WHERE m.organization_id = $1 AND m.status = 'active' AND u.status = 'active'
               AND rp.permission_code = 'finance.collections'
             ORDER BY u.display_name, u.id",
        )
        .bind(organization.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(Collector {
                    user_id: UserId::from_uuid(r.try_get("id").map_err(db)?),
                    name: r.try_get("display_name").map_err(db)?,
                })
            })
            .collect()
    }

    async fn worklist(
        &self,
        organization: OrganizationId,
        filter: &WorklistFilter,
    ) -> AppResult<WorklistPage> {
        let (low, high) = filter.band.map(|b| b.days()).unzip();
        let sql = format!(
            "WITH od AS (
                 SELECT oi.customer_id, sum(oi.balance_due) AS overdue,
                        max($2::date - coalesce(oi.due_date, oi.entry_date)) AS oldest
                 FROM finance_open_items oi
                 JOIN finance_accounts a ON a.id = oi.account_id AND a.kind = 'receivable'
                 WHERE oi.organization_id = $1 AND oi.side = 'debit' AND oi.balance_due > 0
                   AND coalesce(oi.due_date, oi.entry_date) < $2
                 GROUP BY oi.customer_id),
             pr AS (
                 SELECT p.id, p.customer_id, {status} AS state
                 FROM payment_promises p
                 CROSS JOIN LATERAL (
                     SELECT payment_promise_paid(p.organization_id, p.customer_id, p.created_at,
                                                 LEAST(p.due_on, $2)) AS paid) q
                 WHERE p.organization_id = $1 AND p.replaced_by IS NULL),
             w AS (
                 SELECT c.id, c.code, c.name, c.status::text AS status,
                        c.status_source::text AS status_source, c.home_branch_id,
                        b.name AS branch_name, coalesce(od.overdue, 0) AS overdue, od.oldest,
                        ca.assignee_id, pr.id AS promise_id
                 FROM customers c
                 LEFT JOIN od ON od.customer_id = c.id
                 LEFT JOIN pr ON pr.customer_id = c.id
                 LEFT JOIN collection_assignments ca
                   ON ca.organization_id = c.organization_id AND ca.customer_id = c.id
                 LEFT JOIN branches b
                   ON b.organization_id = c.organization_id AND b.id = c.home_branch_id
                 WHERE c.organization_id = $1
                   AND (od.customer_id IS NOT NULL
                        OR pr.state IN ('open', 'broken', 'partly_kept'))
                   AND ($3::uuid IS NULL OR ca.assignee_id = $3)
                   AND ($4::uuid IS NULL OR c.home_branch_id = $4)
                   AND (NOT $5 OR pr.state IN ('broken', 'partly_kept'))
                   AND ($6::integer IS NULL OR od.oldest >= $6)
                   AND ($7::integer IS NULL OR od.oldest <= $7))
             SELECT w.id, w.code, w.name, w.status, w.status_source, w.home_branch_id,
                    w.branch_name, w.overdue::text AS overdue_text, w.oldest, w.assignee_id,
                    w.promise_id, count(*) OVER () AS total,
                    EXISTS (SELECT 1 FROM write_offs wo
                            WHERE wo.organization_id = $1 AND wo.customer_id = w.id
                              AND wo.status = 'requested') AS write_off_requested,
                    (SELECT max(k.started_at) FROM sales_calls k
                     WHERE k.organization_id = $1 AND k.customer_id = w.id
                       AND k.purpose = 'collections') AS last_call_at
             FROM w
             ORDER BY w.overdue * coalesce(w.oldest, 0) DESC, w.overdue DESC, w.name, w.id
             LIMIT $8 OFFSET $9",
            status = status_sql("q.paid", "$2")
        );
        let rows = sqlx::query(AssertSqlSafe(sql))
            .bind(organization.as_uuid())
            .bind(filter.as_of)
            .bind(filter.assignee.map(|u| u.as_uuid()))
            .bind(filter.branch.map(|b| b.as_uuid()))
            .bind(filter.broken_only)
            .bind(low.map(|d| d as i32))
            .bind(high.flatten().map(|d| d as i32))
            .bind(i64::from(filter.limit))
            .bind(i64::from(filter.offset))
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        let promise_ids: Vec<Uuid> = rows
            .iter()
            .filter_map(|r| r.try_get::<Option<Uuid>, _>("promise_id").ok().flatten())
            .collect();
        let sql = format!(
            "SELECT {} FROM payment_promises p WHERE p.organization_id = $1 AND p.id = ANY($2)",
            promise_columns("$3::date")
        );
        let mut promises = std::collections::BTreeMap::new();
        for r in sqlx::query(AssertSqlSafe(sql))
            .bind(organization.as_uuid())
            .bind(&promise_ids)
            .bind(filter.as_of)
            .fetch_all(&self.pool)
            .await
            .map_err(db)?
        {
            let p = promise_row(&r, filter.as_of)?;
            promises.insert(p.id.as_uuid(), p);
        }
        let total = rows
            .first()
            .map(|r| r.try_get::<i64, _>("total"))
            .transpose()
            .map_err(db)?
            .unwrap_or(0);
        let items = rows
            .iter()
            .map(|r| {
                let promise: Option<Uuid> = r.try_get("promise_id").map_err(db)?;
                Ok(WorklistRow {
                    customer_id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                    customer_code: r.try_get("code").map_err(db)?,
                    customer_name: r.try_get("name").map_err(db)?,
                    status: r.try_get("status").map_err(db)?,
                    status_source: r.try_get("status_source").map_err(db)?,
                    home_branch_id: r
                        .try_get::<Option<Uuid>, _>("home_branch_id")
                        .map_err(db)?
                        .map(BranchId::from_uuid),
                    home_branch_name: r.try_get("branch_name").map_err(db)?,
                    overdue: parse_money(&r.try_get::<String, _>("overdue_text").map_err(db)?)?,
                    oldest_days: r.try_get("oldest").map_err(db)?,
                    assignee_id: r
                        .try_get::<Option<Uuid>, _>("assignee_id")
                        .map_err(db)?
                        .map(UserId::from_uuid),
                    promise: promise.and_then(|id| promises.remove(&id)),
                    write_off_requested: r.try_get("write_off_requested").map_err(db)?,
                    last_call_at: r.try_get("last_call_at").map_err(db)?,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        Ok(WorklistPage { items, total })
    }

    async fn assign(
        &self,
        meta: &CommandMeta,
        customer: CustomerId,
        assignee: Option<UserId>,
    ) -> AppResult<bool> {
        let org = meta.organization_id;
        let by = meta
            .actor
            .user_id()
            .ok_or_else(|| AppError::Forbidden("assigned by a signed-in person".into()))?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        // The customer's row orders concurrent assignments.
        sqlx::query("SELECT 1 FROM customers WHERE organization_id = $1 AND id = $2 FOR SHARE")
            .bind(org.as_uuid())
            .bind(customer.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .ok_or(AppError::NotFound("customer"))?;
        let before: Option<Uuid> = sqlx::query_scalar(
            "SELECT assignee_id FROM collection_assignments
             WHERE organization_id = $1 AND customer_id = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(customer.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        if before == assignee.map(|u| u.as_uuid()) {
            return Ok(false);
        }
        match assignee {
            Some(u) => {
                sqlx::query(
                    "INSERT INTO collection_assignments (organization_id, customer_id,
                         assignee_id, assigned_by)
                     VALUES ($1, $2, $3, $4)
                     ON CONFLICT (organization_id, customer_id) DO UPDATE
                     SET assignee_id = EXCLUDED.assignee_id, assigned_by = EXCLUDED.assigned_by,
                         assigned_at = now()",
                )
                .bind(org.as_uuid())
                .bind(customer.as_uuid())
                .bind(u.as_uuid())
                .bind(by.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
            None => {
                sqlx::query(
                    "DELETE FROM collection_assignments
                     WHERE organization_id = $1 AND customer_id = $2",
                )
                .bind(org.as_uuid())
                .bind(customer.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
        }
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "finance.collections.assigned",
                object_type: "customer",
                object_id: Some(customer.as_uuid()),
                reason: None,
                changes: json!({"before": {"assignee_id": before},
                                "after": {"assignee_id": assignee}}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(true)
    }

    async fn record_promise(&self, meta: &CommandMeta, new: &NewPromise) -> AppResult<Promise> {
        const SCOPE: &str = "finance.promises.record";
        let org = meta.organization_id;
        let by = meta
            .actor
            .user_id()
            .ok_or_else(|| AppError::Forbidden("promises are recorded by a person".into()))?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(p) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(p);
        }
        let id = PaymentPromiseId::new();
        let today = new.promised_on;
        // The current promise, locked: replaced now, superseded when still open today, and
        // stamped broken when its date passed short before the rules job saw it.
        let sql = format!(
            "SELECT p.id, {status} AS state, p.broken_at IS NULL AS unstamped,
                    p.amount::text AS amount, p.due_on, q.paid::text AS paid
             FROM payment_promises p
             CROSS JOIN LATERAL (
                 SELECT payment_promise_paid(p.organization_id, p.customer_id, p.created_at,
                                             LEAST(p.due_on, $3)) AS paid) q
             WHERE p.organization_id = $1 AND p.customer_id = $2 AND p.replaced_by IS NULL
             FOR UPDATE OF p",
            status = status_sql("q.paid", "$3")
        );
        let current = sqlx::query(AssertSqlSafe(sql))
            .bind(org.as_uuid())
            .bind(new.customer.as_uuid())
            .bind(today)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
        let mut replaced = None;
        if let Some(r) = current {
            let old: Uuid = r.try_get("id").map_err(db)?;
            let state: String = r.try_get("state").map_err(db)?;
            let open = state == PromiseStatus::Open.as_str();
            let unstamped: bool = r.try_get("unstamped").map_err(db)?;
            let broken = unstamped
                && (state == PromiseStatus::Broken.as_str()
                    || state == PromiseStatus::PartlyKept.as_str());
            sqlx::query(
                "UPDATE payment_promises
                 SET replaced_by = $3, superseded_at = CASE WHEN $4 THEN now() END,
                     broken_at = CASE WHEN $5 THEN now() ELSE broken_at END
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(old)
            .bind(id.as_uuid())
            .bind(open)
            .bind(broken)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            if broken {
                // The same record the rules job writes, by the person who replaced it.
                let due_on: Date = r.try_get("due_on").map_err(db)?;
                audit_meta(
                    &mut tx,
                    meta,
                    AuditEntry {
                        action: "finance.promise.broken",
                        object_type: "payment_promise",
                        object_id: Some(old),
                        reason: None,
                        changes: json!({
                            "customer_id": new.customer,
                            "amount": r.try_get::<String, _>("amount").map_err(db)?,
                            "due_on": due_on.to_string(),
                            "paid": r.try_get::<String, _>("paid").map_err(db)?,
                            "as_of": today.to_string(),
                            "replaced_by": id.as_uuid(),
                        }),
                    },
                )
                .await?;
            }
            replaced = Some((old, open));
        }
        sqlx::query(
            "INSERT INTO payment_promises (id, organization_id, customer_id, amount, promised_on,
                 due_on, call_id, note, created_by)
             VALUES ($1, $2, $3, $4::numeric, $5, $6, $7, $8, $9)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(new.customer.as_uuid())
        .bind(new.amount.as_decimal().to_string())
        .bind(new.promised_on)
        .bind(new.due_on)
        .bind(new.call.map(|c| c.as_uuid()))
        .bind(new.note.as_deref())
        .bind(by.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((_, name)) if name == "payment_promises_current" => AppError::InvalidState(
                "another promise was just recorded for this customer: reload".into(),
            ),
            _ => db(e),
        })?;
        let p = load_promise(&mut tx, org, id, today).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "finance.promise.recorded",
                object_type: "payment_promise",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({
                    "after": {"customer_id": new.customer, "amount": p.amount,
                              "due_on": p.due_on.to_string(), "call_id": p.call_id,
                              "note": p.note},
                    "replaces": replaced.map(|(old, _)| old),
                    "superseded": replaced.is_some_and(|(_, open)| open),
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &p).await?;
        tx.commit().await.map_err(|e| match constraint(&e) {
            Some((_, name)) if name.starts_with("payment_promises") => AppError::InvalidState(
                "another promise was just recorded for this customer: reload".into(),
            ),
            _ => db(e),
        })?;
        Ok(p)
    }

    async fn promises(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        as_of: Date,
        limit: u32,
    ) -> AppResult<Vec<Promise>> {
        let sql = format!(
            "SELECT {} FROM payment_promises p
             WHERE p.organization_id = $1 AND p.customer_id = $2
             ORDER BY (p.replaced_by IS NULL) DESC, p.created_at DESC, p.id DESC LIMIT $4",
            promise_columns("$3::date")
        );
        sqlx::query(AssertSqlSafe(sql))
            .bind(organization.as_uuid())
            .bind(customer.as_uuid())
            .bind(as_of)
            .bind(i64::from(limit))
            .fetch_all(&self.pool)
            .await
            .map_err(db)?
            .iter()
            .map(|r| promise_row(r, as_of))
            .collect()
    }

    async fn add_note(&self, meta: &CommandMeta, new: &NewNote) -> AppResult<CollectionNote> {
        const SCOPE: &str = "finance.collection_notes.add";
        let org = meta.organization_id;
        let by = meta
            .actor
            .user_id()
            .ok_or_else(|| AppError::Forbidden("notes are written by a person".into()))?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(n) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(n);
        }
        let id = CollectionNoteId::new();
        let r = sqlx::query(
            "INSERT INTO collection_notes (id, organization_id, customer_id, body,
                 suggests_write_off, call_id, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             RETURNING id, customer_id, body, suggests_write_off, call_id, created_by, created_at",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(new.customer.as_uuid())
        .bind(&new.body)
        .bind(new.suggests_write_off)
        .bind(new.call.map(|c| c.as_uuid()))
        .bind(by.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let n = note_row(&r)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "finance.collection_note.added",
                object_type: "collection_note",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"after": {"customer_id": n.customer_id,
                                          "suggests_write_off": n.suggests_write_off,
                                          "call_id": n.call_id}}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &n).await?;
        tx.commit().await.map_err(db)?;
        Ok(n)
    }

    async fn notes(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        limit: u32,
    ) -> AppResult<Vec<CollectionNote>> {
        sqlx::query(
            "SELECT id, customer_id, body, suggests_write_off, call_id, created_by, created_at
             FROM collection_notes WHERE organization_id = $1 AND customer_id = $2
             ORDER BY created_at DESC, id DESC LIMIT $3",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(note_row)
        .collect()
    }

    async fn payment_behaviour(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        as_of: Date,
        months: i64,
    ) -> AppResult<PaymentBehaviour> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        // Invoices: receivable debits of sales and opening invoices that are not reversals.
        let r = sqlx::query(
            "WITH inv AS (
                 SELECT fl.id, e.entry_date, coalesce(fl.due_date, e.entry_date) AS due, fl.debit
                 FROM finance_lines fl
                 JOIN finance_accounts a ON a.id = fl.account_id AND a.kind = 'receivable'
                 JOIN finance_entries e ON e.id = fl.entry_id
                 WHERE fl.organization_id = $1 AND fl.customer_id = $2 AND fl.debit > 0
                   AND e.reverses_entry_id IS NULL
                   AND e.source_type IN ('sales_invoice', 'opening_invoice')
                   AND e.entry_date <= $3)
             SELECT
               (SELECT min(entry_date) FROM inv) AS first_invoice,
               (SELECT coalesce(sum(debit), 0)::text FROM inv
                 WHERE entry_date > ($3::date - make_interval(months => $4::int))::date) AS invoiced,
               (SELECT round(sum(m.amount * (pe.entry_date - inv.entry_date)) / sum(m.amount), 1)::text
                FROM inv
                JOIN finance_matches m ON m.debit_line_id = inv.id AND m.undone_at IS NULL
                JOIN finance_lines pl ON pl.id = m.credit_line_id
                JOIN finance_entries pe ON pe.id = pl.entry_id
                WHERE inv.entry_date > ($3::date - make_interval(months => $4::int))::date
                  AND pe.source_type = 'customer_payment') AS days_to_pay,
               (SELECT count(*) FROM inv
                 WHERE inv.due > ($3::date - make_interval(months => $4::int))::date AND inv.due < $3)
                 AS invoices_due,
               (SELECT count(*) FROM inv
                 LEFT JOIN finance_open_items oi ON oi.line_id = inv.id
                 WHERE inv.due > ($3::date - make_interval(months => $4::int))::date AND inv.due < $3
                   AND (coalesce(oi.balance_due, 0) > 0
                        OR EXISTS (SELECT 1 FROM finance_matches m
                                   JOIN finance_lines pl ON pl.id = m.credit_line_id
                                   JOIN finance_entries pe ON pe.id = pl.entry_id
                                   WHERE m.debit_line_id = inv.id AND m.undone_at IS NULL
                                     AND pe.entry_date > inv.due))) AS paid_late",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .bind(as_of)
        .bind(i32::try_from(months).unwrap_or(12))
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
        let first: Option<Date> = r.try_get("first_invoice").map_err(db)?;
        let window = months;
        let months = first.map_or(0, |f| months_since(f, as_of).clamp(0, window));
        let days: Option<String> = r.try_get("days_to_pay").map_err(db)?;
        let last = sqlx::query(
            "SELECT id, year, number, payment_date, amount::text AS amount, method::text AS method,
                    CASE WHEN reversal_kind = 'bounced' THEN reversed_at END AS bounced_at
             FROM customer_payments WHERE organization_id = $1 AND customer_id = $2
             ORDER BY payment_date DESC, year DESC, number DESC LIMIT 1",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .map(|p| -> AppResult<LastPayment> {
            let year: i16 = p.try_get("year").map_err(db)?;
            let number: i64 = p.try_get("number").map_err(db)?;
            Ok(LastPayment {
                id: p.try_get("id").map_err(db)?,
                document: document_code("RCP", i32::from(year), number),
                date: p.try_get("payment_date").map_err(db)?,
                amount: parse_money(&p.try_get::<String, _>("amount").map_err(db)?)?,
                method: p.try_get("method").map_err(db)?,
                bounced_at: p.try_get("bounced_at").map_err(db)?,
            })
        })
        .transpose()?;
        let oldest = sqlx::query(
            "SELECT COALESCE(oi.due_date, oi.entry_date) AS due, oi.balance_due::text AS due_text,
                    COALESCE('INV-' || si.year || '-' || lpad(si.number::text, 5, '0'),
                             oinv.invoice_number,
                             'JE-' || e.year || '-' || lpad(e.number::text, 5, '0')) AS document
             FROM finance_open_items oi
             JOIN finance_accounts a ON a.id = oi.account_id AND a.kind = 'receivable'
             JOIN finance_lines l ON l.id = oi.line_id
             JOIN finance_entries e ON e.id = l.entry_id
             LEFT JOIN sales_invoices si
               ON e.source_type = 'sales_invoice' AND si.id = e.source_id
             LEFT JOIN opening_invoices oinv
               ON e.source_type = 'opening_invoice' AND oinv.id = e.source_id
             WHERE oi.organization_id = $1 AND oi.customer_id = $2 AND oi.side = 'debit'
               AND oi.balance_due > 0 AND COALESCE(oi.due_date, oi.entry_date) < $3
             ORDER BY due, oi.line_id LIMIT 1",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .bind(as_of)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .map(|o| -> AppResult<OldestOverdue> {
            let due: Date = o.try_get("due").map_err(db)?;
            Ok(OldestOverdue {
                document: o.try_get("document").map_err(db)?,
                due_date: due,
                days: (as_of - due).whole_days(),
                balance_due: parse_money(&o.try_get::<String, _>("due_text").map_err(db)?)?,
            })
        })
        .transpose()?;
        Ok(PaymentBehaviour {
            months_of_history: months,
            invoiced: parse_money(&r.try_get::<String, _>("invoiced").map_err(db)?)?,
            average_days_to_pay: days
                .map(|d| Decimal::from_str_exact(&d).map_err(AppError::internal))
                .transpose()?,
            invoices_due: r.try_get("invoices_due").map_err(db)?,
            paid_late: r.try_get("paid_late").map_err(db)?,
            last_payment: last,
            oldest_overdue: oldest,
        })
    }

    async fn rule_state(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> AppResult<Option<StoredRuleState>> {
        sqlx::query(
            "SELECT as_of, evaluated_at, exempt, holds, warnings, waived FROM credit_rule_states
             WHERE organization_id = $1 AND customer_id = $2",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .map(|r| {
            Ok(StoredRuleState {
                as_of: r.try_get("as_of").map_err(db)?,
                evaluated_at: r.try_get("evaluated_at").map_err(db)?,
                exempt: r.try_get("exempt").map_err(db)?,
                holds: findings(&r, "holds")?,
                warnings: findings(&r, "warnings")?,
                waived: findings(&r, "waived")?,
            })
        })
        .transpose()
    }

    async fn status_history(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        limit: u32,
    ) -> AppResult<Vec<StatusChange>> {
        sqlx::query(
            "SELECT from_status::text AS from_status, to_status::text AS to_status,
                    source::text AS source, reason, changed_by, actor_label, changed_at
             FROM customer_status_changes WHERE organization_id = $1 AND customer_id = $2
             ORDER BY changed_at DESC, id DESC LIMIT $3",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(StatusChange {
                from_status: r.try_get("from_status").map_err(db)?,
                to_status: r.try_get("to_status").map_err(db)?,
                source: r.try_get("source").map_err(db)?,
                reason: r.try_get("reason").map_err(db)?,
                changed_by: r
                    .try_get::<Option<Uuid>, _>("changed_by")
                    .map_err(db)?
                    .map(UserId::from_uuid),
                actor_label: r.try_get("actor_label").map_err(db)?,
                changed_at: r.try_get("changed_at").map_err(db)?,
            })
        })
        .collect()
    }
}

/// Whole months from `first` to `as_of`.
fn months_since(first: Date, as_of: Date) -> i64 {
    (i64::from(as_of.year()) - i64::from(first.year())) * 12
        + (i64::from(u8::from(as_of.month())) - i64::from(u8::from(first.month())))
        - i64::from(as_of.day() < first.day())
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::months_since;

    #[test]
    fn whole_months_count_from_the_first_invoice() {
        assert_eq!(
            months_since(date!(2025 - 12 - 10), date!(2026 - 12 - 10)),
            12
        );
        assert_eq!(
            months_since(date!(2025 - 12 - 11), date!(2026 - 12 - 10)),
            11
        );
        assert_eq!(
            months_since(date!(2024 - 10 - 01), date!(2026 - 12 - 10)),
            26
        );
    }
}
