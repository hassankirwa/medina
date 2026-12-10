//! Telesales store (plan `sales-orders`, phase 4): call records and callbacks. Each command is
//! one transaction: claim the idempotency key, lock the row, check its version and status,
//! write, audit, store the result.

use medina_application::context::CommandMeta;
use medina_application::ports::telesales::{
    Call, CallFilter, Callback, CallbackChange, CallbackFilter, CompleteCallback, EndCall, NewCall,
    NewCallback, TelesalesStore,
};
use medina_application::{AppError, AppResult};
use medina_domain::sales::calls::{CallStatus, CallbackStatus, call_code};
use medina_domain::shared::ids::{
    BranchId, CallId, CallbackId, CustomerId, OrganizationId, SalesOrderId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db,
};

const CALL_COLUMNS: &str = "k.id, k.number, k.site_id, k.customer_id, c.code AS customer_code, \
     c.name AS customer_name, k.purpose::text AS purpose, k.direction::text AS direction, k.phone, k.agent_id, k.started_at, \
     k.ended_at, k.duration_seconds, k.status::text AS status, k.outcome::text AS outcome, \
     k.notes, k.order_id, o.number AS order_number, k.callback_id, k.version";

const CALL_FROM: &str = "FROM sales_calls k JOIN customers c ON c.id = k.customer_id \
     LEFT JOIN sales_orders o ON o.id = k.order_id";

const CALLBACK_COLUMNS: &str = "b.id, b.site_id, b.customer_id, c.code AS customer_code, \
     c.name AS customer_name, b.purpose::text AS purpose, b.assignee_id, b.due_at, b.reason, b.status::text AS status, \
     b.outcome, b.source_call_id, b.completed_call_id, b.next_callback_id, b.created_by, \
     b.created_at, b.closed_by, b.closed_at, b.version";

const CALLBACK_FROM: &str = "FROM sales_callbacks b JOIN customers c ON c.id = b.customer_id";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("calls are recorded by a signed-in person".into()))
}

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse()
        .map_err(|e| AppError::internal(format!("stored call data is invalid: {e}")))
}

fn call_error(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, name)) if name == "sales_calls_one_open" => AppError::Precondition {
            code: "CALL_IN_PROGRESS",
            message: "you are already on a call: end it before starting another".into(),
        },
        _ => db(e),
    }
}

fn call_row(row: &PgRow) -> AppResult<Call> {
    let direction: String = row.try_get("direction").map_err(db)?;
    let purpose: String = row.try_get("purpose").map_err(db)?;
    let status: String = row.try_get("status").map_err(db)?;
    let outcome: Option<String> = row.try_get("outcome").map_err(db)?;
    Ok(Call {
        id: CallId::from_uuid(row.try_get("id").map_err(db)?),
        number: row.try_get("number").map_err(db)?,
        site_id: BranchId::from_uuid(row.try_get("site_id").map_err(db)?),
        customer_id: CustomerId::from_uuid(row.try_get("customer_id").map_err(db)?),
        customer_code: row.try_get("customer_code").map_err(db)?,
        customer_name: row.try_get("customer_name").map_err(db)?,
        purpose: stored(&purpose)?,
        direction: stored(&direction)?,
        phone: row.try_get("phone").map_err(db)?,
        agent_id: UserId::from_uuid(row.try_get("agent_id").map_err(db)?),
        started_at: row.try_get("started_at").map_err(db)?,
        ended_at: row.try_get("ended_at").map_err(db)?,
        duration_seconds: row.try_get("duration_seconds").map_err(db)?,
        status: stored(&status)?,
        outcome: outcome.as_deref().map(stored).transpose()?,
        notes: row.try_get("notes").map_err(db)?,
        order_id: row
            .try_get::<Option<Uuid>, _>("order_id")
            .map_err(db)?
            .map(SalesOrderId::from_uuid),
        order_number: row.try_get("order_number").map_err(db)?,
        callback_id: row
            .try_get::<Option<Uuid>, _>("callback_id")
            .map_err(db)?
            .map(CallbackId::from_uuid),
        version: row.try_get("version").map_err(db)?,
    })
}

fn callback_row(row: &PgRow) -> AppResult<Callback> {
    let status: String = row.try_get("status").map_err(db)?;
    let purpose: String = row.try_get("purpose").map_err(db)?;
    let call = |c: &str| -> AppResult<Option<CallId>> {
        Ok(row
            .try_get::<Option<Uuid>, _>(c)
            .map_err(db)?
            .map(CallId::from_uuid))
    };
    Ok(Callback {
        id: CallbackId::from_uuid(row.try_get("id").map_err(db)?),
        site_id: BranchId::from_uuid(row.try_get("site_id").map_err(db)?),
        customer_id: CustomerId::from_uuid(row.try_get("customer_id").map_err(db)?),
        customer_code: row.try_get("customer_code").map_err(db)?,
        customer_name: row.try_get("customer_name").map_err(db)?,
        purpose: stored(&purpose)?,
        assignee_id: UserId::from_uuid(row.try_get("assignee_id").map_err(db)?),
        due_at: row.try_get("due_at").map_err(db)?,
        reason: row.try_get("reason").map_err(db)?,
        status: stored(&status)?,
        outcome: row.try_get("outcome").map_err(db)?,
        source_call_id: call("source_call_id")?,
        completed_call_id: call("completed_call_id")?,
        next_callback_id: row
            .try_get::<Option<Uuid>, _>("next_callback_id")
            .map_err(db)?
            .map(CallbackId::from_uuid),
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        closed_by: row
            .try_get::<Option<Uuid>, _>("closed_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        closed_at: row.try_get("closed_at").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
    })
}

async fn load_call(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CallId,
    lock: bool,
) -> AppResult<Option<Call>> {
    let sql = format!(
        "SELECT {CALL_COLUMNS} {CALL_FROM} WHERE k.organization_id = $1 AND k.id = $2{}",
        if lock { " FOR UPDATE OF k" } else { "" }
    );
    sqlx::query(AssertSqlSafe(sql))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(call_row)
        .transpose()
}

async fn load_callback(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CallbackId,
    lock: bool,
) -> AppResult<Option<Callback>> {
    let sql = format!(
        "SELECT {CALLBACK_COLUMNS} {CALLBACK_FROM} WHERE b.organization_id = $1 AND b.id = $2{}",
        if lock { " FOR UPDATE OF b" } else { "" }
    );
    sqlx::query(AssertSqlSafe(sql))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(callback_row)
        .transpose()
}

async fn locked_callback(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CallbackId,
    expected_version: i32,
) -> AppResult<Callback> {
    let c = load_callback(conn, org, id, true)
        .await?
        .ok_or(AppError::NotFound("callback"))?;
    check_version(c.version, expected_version)?;
    if !c.status.is_open() {
        return Err(AppError::InvalidState(format!(
            "the callback is {}",
            c.status.as_str()
        )));
    }
    Ok(c)
}

async fn reload_callback(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CallbackId,
) -> AppResult<Callback> {
    load_callback(conn, org, id, false)
        .await?
        .ok_or_else(|| AppError::internal("callback vanished"))
}

async fn audit(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &str,
    object_type: &'static str,
    id: Uuid,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type,
            object_id: Some(id),
            reason,
            changes,
        },
    )
    .await
}

fn callback_view(c: &Callback) -> serde_json::Value {
    json!({
        "customer_id": c.customer_id,
        "site_id": c.site_id,
        "purpose": c.purpose.as_str(),
        "assignee_id": c.assignee_id,
        "due_at": c.due_at,
        "reason": c.reason,
        "status": c.status.as_str(),
        "outcome": c.outcome,
    })
}

fn call_view(c: &Call) -> serde_json::Value {
    json!({
        "number": call_code(c.number),
        "customer_id": c.customer_id,
        "site_id": c.site_id,
        "purpose": c.purpose.as_str(),
        "direction": c.direction.as_str(),
        "status": c.status.as_str(),
        "outcome": c.outcome.map(|o| o.as_str()),
        "duration_seconds": c.duration_seconds,
        "order_id": c.order_id,
        "callback_id": c.callback_id,
    })
}

async fn insert_callback(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    new: &NewCallback,
) -> AppResult<Callback> {
    let org = meta.organization_id;
    let id = CallbackId::new();
    sqlx::query(
        "INSERT INTO sales_callbacks (id, organization_id, site_id, customer_id, assignee_id,
             due_at, reason, source_call_id, created_by, updated_by, purpose)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9, $10::sales_call_purpose)",
    )
    .bind(id.as_uuid())
    .bind(org.as_uuid())
    .bind(new.site.as_uuid())
    .bind(new.customer.as_uuid())
    .bind(new.assignee.as_uuid())
    .bind(new.due_at)
    .bind(&new.reason)
    .bind(new.source_call.map(|c| c.as_uuid()))
    .bind(user.as_uuid())
    .bind(new.purpose.as_str())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    let c = reload_callback(conn, org, id).await?;
    audit(
        conn,
        meta,
        "sales.callback.created",
        "sales_callback",
        id.as_uuid(),
        None,
        json!({"after": callback_view(&c)}),
    )
    .await?;
    Ok(c)
}

impl TelesalesStore for PgDirectory {
    async fn start_call(&self, meta: &CommandMeta, call: &NewCall) -> AppResult<Call> {
        const SCOPE: &str = "sales.calls.start";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(c) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(c);
        }
        let number: i32 = sqlx::query_scalar(
            "INSERT INTO sales_call_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = sales_call_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = CallId::new();
        sqlx::query(
            "INSERT INTO sales_calls (id, organization_id, number, site_id, customer_id, direction,
                 phone, agent_id, started_at, callback_id, purpose)
             VALUES ($1, $2, $3, $4, $5, $6::sales_call_direction, $7, $8,
                     COALESCE($9, now()), $10, $11::sales_call_purpose)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(number)
        .bind(call.site.as_uuid())
        .bind(call.customer.as_uuid())
        .bind(call.direction.as_str())
        .bind(call.phone.as_deref())
        .bind(user.as_uuid())
        .bind(call.started_at)
        .bind(call.callback.map(|c| c.as_uuid()))
        .bind(call.purpose.as_str())
        .execute(&mut *tx)
        .await
        .map_err(call_error)?;
        let c = load_call(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("call vanished"))?;
        audit(
            &mut tx,
            meta,
            "sales.call.started",
            "sales_call",
            id.as_uuid(),
            None,
            json!({"after": call_view(&c)}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &c).await?;
        tx.commit().await.map_err(db)?;
        Ok(c)
    }

    async fn end_call(&self, meta: &CommandMeta, id: CallId, end: &EndCall) -> AppResult<Call> {
        const SCOPE: &str = "sales.calls.end";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(c) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(c);
        }
        let before = load_call(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("call"))?;
        check_version(before.version, end.expected_version)?;
        if before.status != CallStatus::InProgress {
            return Err(AppError::InvalidState(format!(
                "{} has already ended",
                call_code(before.number)
            )));
        }
        if let Some(order) = end.order {
            let customer: Option<Uuid> = sqlx::query_scalar(
                "SELECT customer_id FROM sales_orders WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(order.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            match customer {
                None => return Err(AppError::field("order_id", "is not an order")),
                Some(c) if c != before.customer_id.as_uuid() => {
                    return Err(AppError::field(
                        "order_id",
                        "is an order of another customer",
                    ));
                }
                Some(_) => {}
            }
        }
        sqlx::query(
            "UPDATE sales_calls SET status = 'ended', ended_at = now(),
                 duration_seconds = COALESCE($3,
                     LEAST(14400, GREATEST(0, extract(epoch FROM now() - started_at)::integer))),
                 outcome = $4::sales_call_outcome, notes = $5, order_id = $6,
                 version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(end.duration_seconds)
        .bind(end.outcome.as_str())
        .bind(end.notes.as_deref())
        .bind(end.order.map(|o| o.as_uuid()))
        .execute(&mut *tx)
        .await
        .map_err(call_error)?;
        let c = load_call(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("call vanished"))?;
        audit(
            &mut tx,
            meta,
            "sales.call.ended",
            "sales_call",
            id.as_uuid(),
            None,
            json!({"before": call_view(&before), "after": call_view(&c)}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &c).await?;
        tx.commit().await.map_err(db)?;
        Ok(c)
    }

    async fn get_call(&self, org: OrganizationId, id: CallId) -> AppResult<Option<Call>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_call(&mut conn, org, id, false).await
    }

    async fn list_calls(&self, org: OrganizationId, filter: &CallFilter) -> AppResult<Vec<Call>> {
        let visible: Vec<Uuid> = filter.visible.iter().map(|b| b.as_uuid()).collect();
        let sql = format!(
            "SELECT {CALL_COLUMNS} {CALL_FROM}
             WHERE k.organization_id = $1
               AND (k.site_id = ANY($2) OR ($8 AND k.purpose = 'collections'))
               AND ($3::uuid IS NULL OR k.customer_id = $3)
               AND ($4::uuid IS NULL OR k.agent_id = $4)
               AND ($5::uuid IS NULL OR k.site_id = $5)
               AND ($6::integer IS NULL OR k.number < $6)
               AND ($9::text IS NULL OR k.purpose::text = $9)
             ORDER BY k.number DESC LIMIT $7"
        );
        let rows = sqlx::query(AssertSqlSafe(sql))
            .bind(org.as_uuid())
            .bind(&visible)
            .bind(filter.customer.map(|c| c.as_uuid()))
            .bind(filter.agent.map(|a| a.as_uuid()))
            .bind(filter.site.map(|s| s.as_uuid()))
            .bind(filter.before)
            .bind(i64::from(filter.limit))
            .bind(filter.collections_anywhere)
            .bind(filter.purpose.map(|p| p.as_str()))
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        rows.iter().map(call_row).collect()
    }

    async fn create_callback(&self, meta: &CommandMeta, new: &NewCallback) -> AppResult<Callback> {
        const SCOPE: &str = "sales.callbacks.create";
        let user = actor(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(c) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(c);
        }
        let c = insert_callback(&mut tx, meta, user, new).await?;
        complete(&mut tx, meta, SCOPE, &c).await?;
        tx.commit().await.map_err(db)?;
        Ok(c)
    }

    async fn change_callback(
        &self,
        meta: &CommandMeta,
        id: CallbackId,
        change: &CallbackChange,
    ) -> AppResult<Callback> {
        const SCOPE: &str = "sales.callbacks.change";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(c) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(c);
        }
        let before = locked_callback(&mut tx, org, id, change.expected_version).await?;
        sqlx::query(
            "UPDATE sales_callbacks SET assignee_id = $3, due_at = $4, reason = $5,
                 updated_by = $6, updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(change.assignee.as_uuid())
        .bind(change.due_at)
        .bind(&change.reason)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let c = reload_callback(&mut tx, org, id).await?;
        audit(
            &mut tx,
            meta,
            "sales.callback.rescheduled",
            "sales_callback",
            id.as_uuid(),
            None,
            json!({"before": callback_view(&before), "after": callback_view(&c)}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &c).await?;
        tx.commit().await.map_err(db)?;
        Ok(c)
    }

    async fn start_callback(
        &self,
        meta: &CommandMeta,
        id: CallbackId,
        expected_version: i32,
    ) -> AppResult<Callback> {
        const SCOPE: &str = "sales.callbacks.start";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(c) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(c);
        }
        let before = locked_callback(&mut tx, org, id, expected_version).await?;
        if before.status != CallbackStatus::Open {
            return Err(AppError::InvalidState(
                "the callback is already in progress".into(),
            ));
        }
        sqlx::query(
            "UPDATE sales_callbacks SET status = 'in_progress', updated_by = $3,
                 updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let c = reload_callback(&mut tx, org, id).await?;
        audit(
            &mut tx,
            meta,
            "sales.callback.started",
            "sales_callback",
            id.as_uuid(),
            None,
            json!({"before": callback_view(&before), "after": callback_view(&c)}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &c).await?;
        tx.commit().await.map_err(db)?;
        Ok(c)
    }

    async fn complete_callback(
        &self,
        meta: &CommandMeta,
        id: CallbackId,
        done: &CompleteCallback,
    ) -> AppResult<Callback> {
        const SCOPE: &str = "sales.callbacks.complete";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(c) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(c);
        }
        let before = locked_callback(&mut tx, org, id, done.expected_version).await?;
        let next = match &done.next {
            Some(n) => Some(insert_callback(&mut tx, meta, user, n).await?.id),
            None => None,
        };
        sqlx::query(
            "UPDATE sales_callbacks SET status = 'completed', outcome = $3, completed_call_id = $4,
                 next_callback_id = $5, closed_by = $6, closed_at = now(), updated_by = $6,
                 updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(&done.outcome)
        .bind(done.call.map(|c| c.as_uuid()))
        .bind(next.map(|n| n.as_uuid()))
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let c = reload_callback(&mut tx, org, id).await?;
        audit(
            &mut tx,
            meta,
            "sales.callback.completed",
            "sales_callback",
            id.as_uuid(),
            None,
            json!({"before": callback_view(&before), "after": callback_view(&c),
                   "next_callback_id": next}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &c).await?;
        tx.commit().await.map_err(db)?;
        Ok(c)
    }

    async fn cancel_callback(
        &self,
        meta: &CommandMeta,
        id: CallbackId,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<Callback> {
        const SCOPE: &str = "sales.callbacks.cancel";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(c) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(c);
        }
        let before = locked_callback(&mut tx, org, id, expected_version).await?;
        sqlx::query(
            "UPDATE sales_callbacks SET status = 'cancelled', outcome = $3, closed_by = $4,
                 closed_at = now(), updated_by = $4, updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(reason)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let c = reload_callback(&mut tx, org, id).await?;
        audit(
            &mut tx,
            meta,
            "sales.callback.cancelled",
            "sales_callback",
            id.as_uuid(),
            Some(reason),
            json!({"before": callback_view(&before), "after": callback_view(&c)}),
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &c).await?;
        tx.commit().await.map_err(db)?;
        Ok(c)
    }

    async fn get_callback(
        &self,
        org: OrganizationId,
        id: CallbackId,
    ) -> AppResult<Option<Callback>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_callback(&mut conn, org, id, false).await
    }

    async fn list_callbacks(
        &self,
        org: OrganizationId,
        filter: &CallbackFilter,
    ) -> AppResult<Vec<Callback>> {
        let visible: Vec<Uuid> = filter.visible.iter().map(|b| b.as_uuid()).collect();
        let sql = format!(
            "SELECT {CALLBACK_COLUMNS} {CALLBACK_FROM}
             WHERE b.organization_id = $1
               AND (b.site_id = ANY($2) OR ($9 AND b.purpose = 'collections'))
               AND ($10::text IS NULL OR b.purpose::text = $10)
               AND ($3::uuid IS NULL OR b.customer_id = $3)
               AND ($4::uuid IS NULL OR b.assignee_id = $4)
               AND ($5::uuid IS NULL OR b.site_id = $5)
               AND ($6::boolean IS NULL
                    OR (b.status IN ('open', 'in_progress')) = $6)
               AND ($7::timestamptz IS NULL OR b.due_at < $7)
             ORDER BY CASE WHEN b.status IN ('open', 'in_progress') THEN 0 ELSE 1 END,
                      CASE WHEN b.status IN ('open', 'in_progress') THEN b.due_at END ASC,
                      b.closed_at DESC, b.id
             LIMIT $8"
        );
        let rows = sqlx::query(AssertSqlSafe(sql))
            .bind(org.as_uuid())
            .bind(&visible)
            .bind(filter.customer.map(|c| c.as_uuid()))
            .bind(filter.assignee.map(|a| a.as_uuid()))
            .bind(filter.site.map(|s| s.as_uuid()))
            .bind(filter.open)
            .bind(filter.due_before)
            .bind(i64::from(filter.limit))
            .bind(filter.collections_anywhere)
            .bind(filter.purpose.map(|p| p.as_str()))
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        rows.iter().map(callback_row).collect()
    }

    async fn may_take_callbacks(
        &self,
        org: OrganizationId,
        user: UserId,
        site: BranchId,
    ) -> AppResult<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM memberships m
                 JOIN membership_roles r ON r.membership_id = m.id
                 JOIN role_permissions rp ON rp.role_code = r.role_code
                 WHERE m.organization_id = $1 AND m.user_id = $2 AND m.status = 'active'
                   AND rp.permission_code = 'sales.callback.manage'
                   AND (m.all_branches OR EXISTS (
                        SELECT 1 FROM branch_grants g
                        WHERE g.membership_id = m.id AND g.branch_id = $3)))",
        )
        .bind(org.as_uuid())
        .bind(user.as_uuid())
        .bind(site.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    async fn may_collect(&self, org: OrganizationId, user: UserId) -> AppResult<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM memberships m
                 JOIN membership_roles r ON r.membership_id = m.id
                 JOIN role_permissions rp ON rp.role_code = r.role_code
                 WHERE m.organization_id = $1 AND m.user_id = $2 AND m.status = 'active'
                   AND rp.permission_code = 'finance.collections')",
        )
        .bind(org.as_uuid())
        .bind(user.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    async fn end_of_day_at(
        &self,
        org: OrganizationId,
        site: BranchId,
    ) -> AppResult<OffsetDateTime> {
        sqlx::query_scalar(
            "SELECT (date_trunc('day', now() AT TIME ZONE b.timezone) + interval '1 day')
                        AT TIME ZONE b.timezone
             FROM branches b WHERE b.organization_id = $1 AND b.id = $2",
        )
        .bind(org.as_uuid())
        .bind(site.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("branch"))
    }
}
