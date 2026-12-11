//! Statement runs (finance gaps G2): `statement_runs` and `statement_run_customers`.

use medina_application::context::CommandMeta;
use medina_application::ports::statement_runs::{
    NewStatementRun, RunCustomer, SentVia, StatementRun, StatementRunStore,
};
use medina_application::{AppError, AppResult};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, CustomerId, OrganizationId, StatementRunId, UserId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::finance::user;
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, db, peek};

fn decimal(r: &PgRow, column: &str) -> AppResult<Decimal> {
    let text: String = r.try_get(column).map_err(db)?;
    text.parse()
        .map_err(|_| AppError::internal("bad amount in the database"))
}

fn count(r: &PgRow, column: &str) -> AppResult<u32> {
    let n: i64 = r.try_get(column).map_err(db)?;
    u32::try_from(n).map_err(AppError::internal)
}

const RUN_SELECT: &str =
    "SELECT r.id, r.number, r.branch_id, b.name AS branch_name, r.overdue_only,
       r.period_from, r.as_of, r.created_by, u.display_name AS created_by_name, r.created_at,
       (SELECT count(*) FROM statement_run_customers x
         WHERE x.organization_id = r.organization_id AND x.run_id = r.id) AS customer_count,
       (SELECT count(*) FROM statement_run_customers x
         WHERE x.organization_id = r.organization_id AND x.run_id = r.id
           AND x.sent_at IS NOT NULL) AS sent_count,
       (SELECT coalesce(sum(x.balance), 0)::text FROM statement_run_customers x
         WHERE x.organization_id = r.organization_id AND x.run_id = r.id) AS total
     FROM statement_runs r
     JOIN users u ON u.id = r.created_by
     LEFT JOIN branches b ON b.organization_id = r.organization_id AND b.id = r.branch_id";

fn run_row(r: &PgRow) -> AppResult<StatementRun> {
    let number: i32 = r.try_get("number").map_err(db)?;
    Ok(StatementRun {
        id: StatementRunId::from_uuid(r.try_get("id").map_err(db)?),
        code: format!("SR-{number:05}"),
        branch_id: r
            .try_get::<Option<Uuid>, _>("branch_id")
            .map_err(db)?
            .map(BranchId::from_uuid),
        branch_name: r.try_get("branch_name").map_err(db)?,
        overdue_only: r.try_get("overdue_only").map_err(db)?,
        period_from: r.try_get("period_from").map_err(db)?,
        as_of: r.try_get("as_of").map_err(db)?,
        created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
        created_by_name: r.try_get("created_by_name").map_err(db)?,
        created_at: r.try_get("created_at").map_err(db)?,
        customer_count: count(r, "customer_count")?,
        sent_count: count(r, "sent_count")?,
        total: decimal(r, "total")?,
        customers: Vec::new(),
    })
}

async fn run_in(
    conn: &mut PgConnection,
    organization: OrganizationId,
    id: StatementRunId,
) -> AppResult<Option<StatementRun>> {
    let Some(r) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{RUN_SELECT} WHERE r.organization_id = $1 AND r.id = $2"
    )))
    .bind(organization.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let mut run = run_row(&r)?;
    run.customers = sqlx::query(
        "SELECT x.customer_id, c.code, c.name, k.name AS contact_name, k.phone, k.email,
                x.balance::text AS balance, x.overdue::text AS overdue, x.sent_at,
                su.display_name AS sent_by_name, x.sent_via
         FROM statement_run_customers x
         JOIN customers c ON c.id = x.customer_id
         LEFT JOIN users su ON su.id = x.sent_by
         LEFT JOIN LATERAL (
             SELECT name, phone, email FROM customer_contacts
             -- Only a contact flagged to receive statements: balances never go to anyone
             -- else (no flagged contact, no contact: the run says so).
             WHERE customer_id = c.id AND receives_statements
             ORDER BY (purpose = 'accounts') DESC, is_primary DESC, position LIMIT 1) k ON true
         WHERE x.organization_id = $1 AND x.run_id = $2
         ORDER BY x.position",
    )
    .bind(organization.as_uuid())
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        let via: Option<String> = r.try_get("sent_via").map_err(db)?;
        Ok(RunCustomer {
            customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
            customer_code: r.try_get("code").map_err(db)?,
            customer_name: r.try_get("name").map_err(db)?,
            contact_name: r.try_get("contact_name").map_err(db)?,
            phone: r.try_get("phone").map_err(db)?,
            email: r.try_get("email").map_err(db)?,
            balance: decimal(r, "balance")?,
            overdue: decimal(r, "overdue")?,
            sent_at: r.try_get("sent_at").map_err(db)?,
            sent_by_name: r.try_get("sent_by_name").map_err(db)?,
            sent_via: via
                .map(|v| SentVia::parse(&v).ok_or_else(|| AppError::internal("unknown sent_via")))
                .transpose()?,
        })
    })
    .collect::<AppResult<Vec<_>>>()?;
    Ok(Some(run))
}

const CREATE_SCOPE: &str = "finance.statement_runs.create";

impl StatementRunStore for PgDirectory {
    async fn replayed_run(&self, meta: &CommandMeta) -> AppResult<Option<StatementRun>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        match peek::<StatementRunId>(&mut conn, meta, CREATE_SCOPE).await? {
            None => Ok(None),
            Some(id) => run_in(&mut conn, meta.organization_id, id).await,
        }
    }

    async fn create_run(
        &self,
        meta: &CommandMeta,
        run: &NewStatementRun,
    ) -> AppResult<StatementRun> {
        const SCOPE: &str = CREATE_SCOPE;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<StatementRunId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let by = user(meta)?;
                // Numbers per organization, in order: one run numbered at a time.
                sqlx::query(
                    "SELECT pg_advisory_xact_lock(hashtext('statement_runs:' || $1::text))",
                )
                .bind(org.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                let number: i32 = sqlx::query_scalar(
                    "SELECT coalesce(max(number), 0) + 1 FROM statement_runs
                     WHERE organization_id = $1",
                )
                .bind(org.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                sqlx::query(
                    "INSERT INTO statement_runs (id, organization_id, number, branch_id,
                         overdue_only, period_from, as_of, created_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                )
                .bind(run.id.as_uuid())
                .bind(org.as_uuid())
                .bind(number)
                .bind(run.branch.map(|b| b.as_uuid()))
                .bind(run.overdue_only)
                .bind(run.period_from)
                .bind(run.as_of)
                .bind(by.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                let customers: Vec<Uuid> =
                    run.customers.iter().map(|c| c.customer.as_uuid()).collect();
                let balances: Vec<String> = run
                    .customers
                    .iter()
                    .map(|c| c.balance.to_string())
                    .collect();
                let overdue: Vec<String> = run
                    .customers
                    .iter()
                    .map(|c| c.overdue.to_string())
                    .collect();
                sqlx::query(
                    "INSERT INTO statement_run_customers (organization_id, run_id, customer_id,
                         position, balance, overdue)
                     SELECT $1, $2, c, n::int, b::numeric, o::numeric
                     FROM unnest($3::uuid[], $4::text[], $5::text[]) WITH ORDINALITY
                          AS t(c, b, o, n)",
                )
                .bind(org.as_uuid())
                .bind(run.id.as_uuid())
                .bind(&customers)
                .bind(&balances)
                .bind(&overdue)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                audit_meta(
                    &mut tx,
                    meta,
                    AuditEntry {
                        action: "finance.statement_run.created",
                        object_type: "statement_run",
                        object_id: Some(run.id.as_uuid()),
                        reason: None,
                        changes: json!({"number": number,
                                        "branch_id": run.branch.map(|b| b.as_uuid()),
                                        "overdue_only": run.overdue_only,
                                        "period_from": run.period_from.to_string(),
                                        "as_of": run.as_of.to_string(),
                                        "customers": customers.len()}),
                    },
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &run.id).await?;
                run.id
            }
        };
        let saved = run_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("statement run"))?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }

    async fn get_run(
        &self,
        organization: OrganizationId,
        id: StatementRunId,
    ) -> AppResult<Option<StatementRun>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        run_in(&mut conn, organization, id).await
    }

    async fn list_runs(
        &self,
        organization: OrganizationId,
        limit: u32,
    ) -> AppResult<Vec<StatementRun>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{RUN_SELECT} WHERE r.organization_id = $1 ORDER BY r.number DESC LIMIT $2"
        )))
        .bind(organization.as_uuid())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(run_row)
        .collect()
    }

    async fn mark_sent(
        &self,
        meta: &CommandMeta,
        run: StatementRunId,
        customer: CustomerId,
        via: SentVia,
    ) -> AppResult<bool> {
        let by = user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let sent: Option<Option<time::OffsetDateTime>> = sqlx::query_scalar(
            "SELECT sent_at FROM statement_run_customers
             WHERE organization_id = $1 AND run_id = $2 AND customer_id = $3 FOR UPDATE",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(run.as_uuid())
        .bind(customer.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        match sent {
            None => return Err(AppError::NotFound("customer in this statement run")),
            Some(Some(_)) => return Ok(false),
            Some(None) => {}
        }
        sqlx::query(
            "UPDATE statement_run_customers SET sent_at = now(), sent_by = $4, sent_via = $5
             WHERE organization_id = $1 AND run_id = $2 AND customer_id = $3",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(run.as_uuid())
        .bind(customer.as_uuid())
        .bind(by.as_uuid())
        .bind(via.as_str())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "finance.statement_run.sent",
                object_type: "statement_run",
                object_id: Some(run.as_uuid()),
                reason: None,
                changes: json!({"customer_id": customer.as_uuid(), "via": via.as_str()}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(true)
    }
}
