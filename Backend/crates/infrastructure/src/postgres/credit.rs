//! Customer credit store (plan `sales-customers`, phase 2): limit requests and their decision,
//! balances recorded by finance, balance files, and credit figures. Each command is one
//! transaction with its audit events; limit changes and balances are audited on the customer
//! too, so its history shows them.

use std::collections::BTreeMap;

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::credit::{
    BalanceSource, BalanceUploadRow, BalanceUploadRun, CreditControlFilter, CreditControlRow,
    CreditFigures, CreditLimitRequest, CreditStore, CustomerBalance, CustomerRef, LatestBalance,
    LimitDecision, LimitRequestFilter, LimitRequestStatus, NewBalance, NewBalanceUpload,
    NewLimitRequest, PendingLimit, UploadColumn, UploadCounts, UploadRowStatus, UploadRunStatus,
};
use medina_application::{AppError, AppResult};
use medina_domain::sales::credit::Ageing;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BalanceUploadRunId, BranchId, CreditLimitRequestId, CustomerBalanceId, CustomerId,
    CustomerImportRunId, OrganizationId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

const CHECK_VIOLATION: &str = "23514";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("credit is kept by signed-in staff".into()))
}

fn decimal(row: &PgRow, column: &str) -> AppResult<Decimal> {
    let text: String = row.try_get(column).map_err(db)?;
    Decimal::from_str_exact(&text).map_err(AppError::internal)
}

fn opt_decimal(row: &PgRow, column: &str) -> AppResult<Option<Decimal>> {
    let text: Option<String> = row.try_get(column).map_err(db)?;
    text.as_deref()
        .map(|t| Decimal::from_str_exact(t).map_err(AppError::internal))
        .transpose()
}

fn parse<T: std::str::FromStr>(row: &PgRow, column: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    let text: String = row.try_get(column).map_err(db)?;
    text.parse().map_err(AppError::internal)
}

fn money(d: Decimal) -> String {
    format!("{d:.2}")
}

fn request_code(number: i32) -> String {
    format!("CLR-{number:05}")
}

const REQUEST_SELECT: &str = "SELECT r.id, r.number, r.customer_id, c.code AS customer_code,
        c.name AS customer_name, b.name AS home_branch_name,
        r.current_limit::text AS current_limit, r.requested_limit::text AS requested_limit,
        r.reason, r.status::text AS status, r.import_run_id, r.requested_by,
        u.display_name AS requested_by_name, r.requested_at, d.display_name AS decided_by_name,
        r.decided_at, r.decision_comment, r.version
    FROM credit_limit_requests r
    JOIN customers c ON c.organization_id = r.organization_id AND c.id = r.customer_id
    LEFT JOIN branches b ON b.organization_id = c.organization_id AND b.id = c.home_branch_id
    JOIN users u ON u.id = r.requested_by
    LEFT JOIN users d ON d.id = r.decided_by";

fn request_row(r: &PgRow) -> AppResult<CreditLimitRequest> {
    let number: i32 = r.try_get("number").map_err(db)?;
    Ok(CreditLimitRequest {
        id: CreditLimitRequestId::from_uuid(r.try_get("id").map_err(db)?),
        code: request_code(number),
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        customer_code: r.try_get("customer_code").map_err(db)?,
        customer_name: r.try_get("customer_name").map_err(db)?,
        home_branch_name: r.try_get("home_branch_name").map_err(db)?,
        current_limit: opt_decimal(r, "current_limit")?,
        requested_limit: decimal(r, "requested_limit")?,
        reason: r.try_get("reason").map_err(db)?,
        status: parse(r, "status")?,
        import_run_id: r
            .try_get::<Option<Uuid>, _>("import_run_id")
            .map_err(db)?
            .map(CustomerImportRunId::from_uuid),
        requested_by: UserId::from_uuid(r.try_get("requested_by").map_err(db)?),
        requested_by_name: r.try_get("requested_by_name").map_err(db)?,
        requested_at: r.try_get("requested_at").map_err(db)?,
        decided_by_name: r.try_get("decided_by_name").map_err(db)?,
        decided_at: r.try_get("decided_at").map_err(db)?,
        decision_comment: r.try_get("decision_comment").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
    })
}

async fn load_request(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CreditLimitRequestId,
    lock: bool,
) -> AppResult<Option<CreditLimitRequest>> {
    let lock = if lock { " FOR UPDATE OF r" } else { "" };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{REQUEST_SELECT} WHERE r.organization_id = $1 AND r.id = $2{lock}"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(request_row)
    .transpose()
}

/// Credit figures columns, for a query over `customers c`.
const FIGURES_COLUMNS: &str = "c.credit_limit::text AS credit_limit,
        lb.as_of AS balance_as_of, lb.balance::text AS balance, lb.not_due::text AS not_due,
        lb.days_1_30::text AS days_1_30, lb.days_31_60::text AS days_31_60,
        lb.days_61_90::text AS days_61_90, lb.days_90_plus::text AS days_90_plus,
        coalesce(lb.from_ledger, false) AS from_ledger, p.id AS pending_id, p.number AS pending_number,
        p.requested_limit::text AS pending_limit,
        customer_open_orders(c.organization_id, c.id)::text AS open_orders";

/// The balance in force and the open request of `customers c`. A customer with entries on
/// a receivable account takes its balance from the ledger on today's date in Nairobi: open
/// debits less unmatched credits, the debits aged by due date. The others keep the latest
/// balance finance recorded (BD-48).
pub(super) const FIGURES_JOINS: &str = "LEFT JOIN LATERAL (
         SELECT count(*) > 0 AS history,
                (now() AT TIME ZONE 'Africa/Nairobi')::date AS as_of,
                coalesce(sum(CASE WHEN oi.side = 'debit' THEN oi.balance_due
                                  ELSE -oi.balance_due END), 0) AS balance,
                coalesce(sum(oi.balance_due) FILTER (WHERE oi.side = 'debit' AND oi.age <= 0), 0)
                    AS not_due,
                coalesce(sum(oi.balance_due) FILTER (WHERE oi.side = 'debit'
                    AND oi.age BETWEEN 1 AND 30), 0) AS days_1_30,
                coalesce(sum(oi.balance_due) FILTER (WHERE oi.side = 'debit'
                    AND oi.age BETWEEN 31 AND 60), 0) AS days_31_60,
                coalesce(sum(oi.balance_due) FILTER (WHERE oi.side = 'debit'
                    AND oi.age BETWEEN 61 AND 90), 0) AS days_61_90,
                coalesce(sum(oi.balance_due) FILTER (WHERE oi.side = 'debit' AND oi.age > 90), 0)
                    AS days_90_plus
         FROM (SELECT o.side, o.balance_due,
                      (now() AT TIME ZONE 'Africa/Nairobi')::date
                          - coalesce(o.due_date, o.entry_date) AS age
               FROM finance_open_items o
               JOIN finance_accounts a ON a.id = o.account_id AND a.kind::text = 'receivable'
               WHERE o.organization_id = c.organization_id AND o.customer_id = c.id) oi) lg ON true
     LEFT JOIN LATERAL (
         SELECT lg.as_of, true AS from_ledger, lg.balance, lg.not_due, lg.days_1_30,
                lg.days_31_60, lg.days_61_90, lg.days_90_plus
         WHERE lg.history
         UNION ALL
         (SELECT x.as_of, false, x.balance, x.not_due, x.days_1_30, x.days_31_60,
                 x.days_61_90, x.days_90_plus
          FROM customer_balances x WHERE x.customer_id = c.id AND NOT lg.history
          ORDER BY x.as_of DESC, x.recorded_at DESC, x.id DESC LIMIT 1)) lb ON true
     LEFT JOIN credit_limit_requests p ON p.customer_id = c.id AND p.status = 'submitted'";

fn figures_row(r: &PgRow) -> AppResult<CreditFigures> {
    let balance = match opt_decimal(r, "balance")? {
        Some(balance) => Some(LatestBalance {
            as_of: r.try_get("balance_as_of").map_err(db)?,
            balance,
            from_ledger: r.try_get("from_ledger").map_err(db)?,
            ageing: Ageing {
                not_due: decimal(r, "not_due")?,
                days_1_30: decimal(r, "days_1_30")?,
                days_31_60: decimal(r, "days_31_60")?,
                days_61_90: decimal(r, "days_61_90")?,
                days_90_plus: decimal(r, "days_90_plus")?,
            },
        }),
        None => None,
    };
    let pending = match r.try_get::<Option<Uuid>, _>("pending_id").map_err(db)? {
        Some(id) => Some(PendingLimit {
            id: CreditLimitRequestId::from_uuid(id),
            code: request_code(r.try_get("pending_number").map_err(db)?),
            requested_limit: decimal(r, "pending_limit")?,
        }),
        None => None,
    };
    Ok(CreditFigures {
        credit_limit: opt_decimal(r, "credit_limit")?,
        balance,
        pending,
        open_orders: decimal(r, "open_orders")?,
    })
}

const BALANCE_SELECT: &str = "SELECT x.id, x.customer_id, x.as_of, x.balance::text AS balance,
        x.not_due::text AS not_due, x.days_1_30::text AS days_1_30,
        x.days_31_60::text AS days_31_60, x.days_61_90::text AS days_61_90,
        x.days_90_plus::text AS days_90_plus, x.source::text AS source, x.upload_run_id,
        x.note, u.display_name AS recorded_by_name, x.recorded_at
    FROM customer_balances x JOIN users u ON u.id = x.recorded_by";

fn balance_row(r: &PgRow) -> AppResult<CustomerBalance> {
    let source: String = r.try_get("source").map_err(db)?;
    Ok(CustomerBalance {
        id: CustomerBalanceId::from_uuid(r.try_get("id").map_err(db)?),
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        as_of: r.try_get("as_of").map_err(db)?,
        balance: decimal(r, "balance")?,
        ageing: Ageing {
            not_due: decimal(r, "not_due")?,
            days_1_30: decimal(r, "days_1_30")?,
            days_31_60: decimal(r, "days_31_60")?,
            days_61_90: decimal(r, "days_61_90")?,
            days_90_plus: decimal(r, "days_90_plus")?,
        },
        source: if source == "upload" {
            BalanceSource::Upload
        } else {
            BalanceSource::Manual
        },
        upload_run_id: r
            .try_get::<Option<Uuid>, _>("upload_run_id")
            .map_err(db)?
            .map(BalanceUploadRunId::from_uuid),
        note: r.try_get("note").map_err(db)?,
        recorded_by_name: r.try_get("recorded_by_name").map_err(db)?,
        recorded_at: r.try_get("recorded_at").map_err(db)?,
    })
}

/// Writes one balance and audits it on the customer, in the caller's transaction.
async fn insert_balance(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    b: &NewBalance,
    upload: Option<BalanceUploadRunId>,
) -> AppResult<CustomerBalanceId> {
    let user = actor(meta)?;
    let id = CustomerBalanceId::new();
    sqlx::query(
        "INSERT INTO customer_balances (id, organization_id, customer_id, as_of, balance,
             not_due, days_1_30, days_31_60, days_61_90, days_90_plus, source, upload_run_id,
             note, recorded_by)
         VALUES ($1, $2, $3, $4, $5::numeric, $6::numeric, $7::numeric, $8::numeric,
                 $9::numeric, $10::numeric, $11::customer_balance_source, $12, $13, $14)",
    )
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(b.customer_id.as_uuid())
    .bind(b.as_of)
    .bind(money(b.balance))
    .bind(money(b.ageing.not_due))
    .bind(money(b.ageing.days_1_30))
    .bind(money(b.ageing.days_31_60))
    .bind(money(b.ageing.days_61_90))
    .bind(money(b.ageing.days_90_plus))
    .bind(if upload.is_some() { "upload" } else { "manual" })
    .bind(upload.map(|u| u.as_uuid()))
    .bind(&b.note)
    .bind(user.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(|e| match constraint(&e) {
        Some((c, _)) if c == "23503" => AppError::NotFound("customer"),
        _ => db(e),
    })?;
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "customer.balance_recorded",
            object_type: "customer",
            object_id: Some(b.customer_id.as_uuid()),
            reason: b.note.as_deref(),
            changes: json!({
                "balance_id": id.as_uuid(),
                "as_of": b.as_of.to_string(),
                "balance": money(b.balance),
                "not_due": money(b.ageing.not_due),
                "days_1_30": money(b.ageing.days_1_30),
                "days_31_60": money(b.ageing.days_31_60),
                "days_61_90": money(b.ageing.days_61_90),
                "days_90_plus": money(b.ageing.days_90_plus),
                "source": if upload.is_some() { "upload" } else { "manual" },
                "upload_run_id": upload.map(|u| u.as_uuid()),
            }),
        },
    )
    .await?;
    Ok(id)
}

async fn load_balance(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CustomerBalanceId,
) -> AppResult<CustomerBalance> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{BALANCE_SELECT} WHERE x.organization_id = $1 AND x.id = $2"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    balance_row(&row)
}

const UPLOAD_SELECT: &str = "SELECT r.id, r.file_name, r.file_sha256, r.sheet,
        r.status::text AS status, r.columns, r.rows, r.total_rows, r.ok_rows, r.error_rows,
        r.applied_rows, r.checked_at, r.applied_at, c.display_name AS checked_by_name,
        a.display_name AS applied_by_name
    FROM balance_upload_runs r
    JOIN users c ON c.id = r.checked_by
    LEFT JOIN users a ON a.id = r.applied_by";

fn count(r: &PgRow, column: &str) -> AppResult<u32> {
    let n: i32 = r.try_get(column).map_err(db)?;
    u32::try_from(n).map_err(AppError::internal)
}

fn upload_row(r: &PgRow, with_rows: bool) -> AppResult<BalanceUploadRun> {
    let status: String = r.try_get("status").map_err(db)?;
    let (columns, rows) = if with_rows {
        let columns: serde_json::Value = r.try_get("columns").map_err(db)?;
        let rows: serde_json::Value = r.try_get("rows").map_err(db)?;
        (
            serde_json::from_value::<Vec<UploadColumn>>(columns).map_err(AppError::internal)?,
            serde_json::from_value::<Vec<BalanceUploadRow>>(rows).map_err(AppError::internal)?,
        )
    } else {
        (Vec::new(), Vec::new())
    };
    Ok(BalanceUploadRun {
        id: BalanceUploadRunId::from_uuid(r.try_get("id").map_err(db)?),
        file_name: r.try_get("file_name").map_err(db)?,
        file_sha256: r.try_get("file_sha256").map_err(db)?,
        sheet: r.try_get("sheet").map_err(db)?,
        status: if status == "applied" {
            UploadRunStatus::Applied
        } else {
            UploadRunStatus::Checked
        },
        columns,
        rows,
        counts: UploadCounts {
            total: count(r, "total_rows")?,
            ok: count(r, "ok_rows")?,
            error: count(r, "error_rows")?,
            applied: r
                .try_get::<Option<i32>, _>("applied_rows")
                .map_err(db)?
                .map(|n| u32::try_from(n).map_err(AppError::internal))
                .transpose()?,
        },
        checked_by_name: r.try_get("checked_by_name").map_err(db)?,
        checked_at: r.try_get("checked_at").map_err(db)?,
        applied_by_name: r.try_get("applied_by_name").map_err(db)?,
        applied_at: r.try_get("applied_at").map_err(db)?,
    })
}

async fn load_upload(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: BalanceUploadRunId,
    lock: bool,
) -> AppResult<Option<BalanceUploadRun>> {
    let lock = if lock { " FOR UPDATE OF r" } else { "" };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{UPLOAD_SELECT} WHERE r.organization_id = $1 AND r.id = $2{lock}"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(|r| upload_row(r, true))
    .transpose()
}

fn n(v: u32) -> AppResult<i32> {
    i32::try_from(v).map_err(AppError::internal)
}

impl CreditStore for PgDirectory {
    async fn request_limit(
        &self,
        meta: &CommandMeta,
        request: &NewLimitRequest,
    ) -> AppResult<CreditLimitRequest> {
        const SCOPE: &str = "customers.credit.request";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(id) = claim::<CreditLimitRequestId>(&mut tx, meta, SCOPE).await? {
            return load_request(&mut tx, org, id, false)
                .await?
                .ok_or_else(|| AppError::internal("replayed limit request vanished"));
        }
        let current: Option<(Option<String>,)> = sqlx::query_as(
            "SELECT credit_limit::text FROM customers
             WHERE organization_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(request.customer_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let Some((current,)) = current else {
            return Err(AppError::NotFound("customer"));
        };
        let current = current
            .as_deref()
            .map(|t| Decimal::from_str_exact(t).map_err(AppError::internal))
            .transpose()?;
        medina_domain::sales::credit::limit_change(current, request.requested_limit)
            .map_err(|e| AppError::field(e.field, e.message))?;
        let number: i32 = sqlx::query_scalar(
            "INSERT INTO credit_limit_request_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = credit_limit_request_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = CreditLimitRequestId::new();
        sqlx::query(
            "INSERT INTO credit_limit_requests (id, organization_id, number, customer_id,
                 current_limit, requested_limit, reason, import_run_id, requested_by)
             VALUES ($1, $2, $3, $4, $5::numeric, $6::numeric, $7, $8, $9)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(number)
        .bind(request.customer_id.as_uuid())
        .bind(current.map(money))
        .bind(money(request.requested_limit))
        .bind(&request.reason)
        .bind(request.import_run_id.map(|i| i.as_uuid()))
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, name))
                if c == UNIQUE_VIOLATION && name == "credit_limit_requests_one_open" =>
            {
                AppError::Duplicate {
                    code: "LIMIT_REQUEST_OPEN",
                    message: "this customer already has an open credit limit request: decide or \
                              withdraw it first"
                        .into(),
                }
            }
            _ => db(e),
        })?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "customer.credit_limit_requested",
                object_type: "customer",
                object_id: Some(request.customer_id.as_uuid()),
                reason: Some(&request.reason),
                changes: json!({
                    "request_id": id.as_uuid(),
                    "request": request_code(number),
                    "current_limit": current.map(money),
                    "requested_limit": money(request.requested_limit),
                    "import_run_id": request.import_run_id.map(|i| i.as_uuid()),
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &id).await?;
        let saved = load_request(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("limit request vanished"))?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }

    async fn decide_limit(
        &self,
        meta: &CommandMeta,
        id: CreditLimitRequestId,
        expected_version: i32,
        decision: LimitDecision,
        comment: Option<&str>,
    ) -> AppResult<CreditLimitRequest> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before = load_request(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("credit limit request"))?;
        check_version(before.version, expected_version)?;
        if before.status != LimitRequestStatus::Submitted {
            return Err(AppError::InvalidState(format!(
                "{} is already {}",
                before.code,
                before.status.as_str()
            )));
        }
        let (status, action) = match decision {
            LimitDecision::Approve => ("approved", "customer.credit_limit_approved"),
            LimitDecision::Reject => ("rejected", "customer.credit_limit_rejected"),
            LimitDecision::Withdraw => ("withdrawn", "customer.credit_limit_withdrawn"),
        };
        sqlx::query(
            "UPDATE credit_limit_requests
             SET status = $3::credit_limit_request_status, decided_by = $4, decided_at = now(),
                 decision_comment = $5, version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(status)
        .bind(user.as_uuid())
        .bind(comment)
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, name))
                if c == CHECK_VIOLATION && name == "credit_limit_requests_four_eyes" =>
            {
                AppError::SelfApproval
            }
            _ => db(e),
        })?;
        if decision == LimitDecision::Approve {
            // The limit is not part of what the customer form edits: its version stays.
            sqlx::query(
                "UPDATE customers SET credit_limit = $3::numeric, credit_limit_request_id = $4,
                     updated_by = $5, updated_at = now()
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(before.customer_id.as_uuid())
            .bind(money(before.requested_limit))
            .bind(id.as_uuid())
            .bind(user.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action,
                object_type: "customer",
                object_id: Some(before.customer_id.as_uuid()),
                reason: comment,
                changes: json!({
                    "request_id": id.as_uuid(),
                    "request": before.code,
                    "current_limit": before.current_limit.map(money),
                    "requested_limit": money(before.requested_limit),
                }),
            },
        )
        .await?;
        let after = load_request(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("limit request vanished"))?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn get_limit_request(
        &self,
        organization: OrganizationId,
        id: CreditLimitRequestId,
    ) -> AppResult<Option<CreditLimitRequest>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_request(&mut conn, organization, id, false).await
    }

    async fn list_limit_requests(
        &self,
        organization: OrganizationId,
        filter: &LimitRequestFilter,
        page: Page,
    ) -> AppResult<Paged<CreditLimitRequest>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{REQUEST_SELECT}
             WHERE r.organization_id = $1
               AND ($2::text IS NULL OR r.status::text = $2)
               AND ($3::uuid IS NULL OR r.customer_id = $3)
               AND ($4::uuid IS NULL OR r.number < (SELECT number FROM credit_limit_requests
                                                    WHERE organization_id = $1 AND id = $4))
             ORDER BY r.number DESC LIMIT $5"
        )))
        .bind(organization.as_uuid())
        .bind(filter.status.map(|s| s.as_str()))
        .bind(filter.customer.map(|c| c.as_uuid()))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(request_row)
            .collect::<AppResult<Vec<_>>>()?;
        let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
        let next_cursor = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|i| i.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn record_balance(
        &self,
        meta: &CommandMeta,
        balance: &NewBalance,
    ) -> AppResult<CustomerBalance> {
        const SCOPE: &str = "customers.balance.record";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(id) = claim::<CustomerBalanceId>(&mut tx, meta, SCOPE).await? {
            return load_balance(&mut tx, org, id).await;
        }
        let id = insert_balance(&mut tx, meta, balance, None).await?;
        complete(&mut tx, meta, SCOPE, &id).await?;
        let saved = load_balance(&mut tx, org, id).await?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }

    async fn list_balances(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        page: Page,
    ) -> AppResult<Paged<CustomerBalance>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{BALANCE_SELECT}
             WHERE x.organization_id = $1 AND x.customer_id = $2
               AND ($3::uuid IS NULL OR (x.as_of, x.recorded_at, x.id) <
                    (SELECT as_of, recorded_at, id FROM customer_balances
                     WHERE organization_id = $1 AND id = $3))
             ORDER BY x.as_of DESC, x.recorded_at DESC, x.id DESC LIMIT $4"
        )))
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(balance_row)
            .collect::<AppResult<Vec<_>>>()?;
        let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
        let next_cursor = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|i| i.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn credit_figures(
        &self,
        organization: OrganizationId,
        customers: &[CustomerId],
    ) -> AppResult<BTreeMap<CustomerId, CreditFigures>> {
        if customers.is_empty() {
            return Ok(BTreeMap::new());
        }
        let ids: Vec<Uuid> = customers.iter().map(|c| c.as_uuid()).collect();
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT c.id, {FIGURES_COLUMNS} FROM customers c {FIGURES_JOINS}
             WHERE c.organization_id = $1 AND c.id = ANY($2)"
        )))
        .bind(organization.as_uuid())
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok((
                    CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                    figures_row(r)?,
                ))
            })
            .collect()
    }

    async fn credit_control(
        &self,
        organization: OrganizationId,
        filter: &CreditControlFilter,
        page: Page,
    ) -> AppResult<Paged<CreditControlRow>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT c.id, c.code, c.name, c.home_branch_id, b.name AS home_branch_name,
                    c.status::text AS status, c.status_reason, {FIGURES_COLUMNS}
             FROM customers c
             LEFT JOIN branches b ON b.organization_id = c.organization_id AND b.id = c.home_branch_id
             {FIGURES_JOINS}
             WHERE c.organization_id = $1
               AND ($2::uuid IS NULL OR c.home_branch_id = $2)
               AND ($3::text IS NULL OR c.status::text = $3)
               AND (NOT $4 OR (c.credit_limit IS NOT NULL
                               AND COALESCE(lb.balance, 0)
                                   + customer_open_orders(c.organization_id, c.id) > c.credit_limit))
               AND (NOT $5 OR COALESCE(lb.days_31_60 + lb.days_61_90 + lb.days_90_plus, 0) > 0)
               AND ($6::uuid IS NULL
                    OR (c.name, c.id) > (SELECT name, id FROM customers
                                         WHERE organization_id = $1 AND id = $6))
             ORDER BY c.name, c.id LIMIT $7"
        )))
        .bind(organization.as_uuid())
        .bind(filter.home_branch.map(|b| b.as_uuid()))
        .bind(filter.status.map(|s| s.as_str()))
        .bind(filter.over_limit)
        .bind(filter.overdue_30_plus)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|r| {
                Ok(CreditControlRow {
                    customer_id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                    code: r.try_get("code").map_err(db)?,
                    name: r.try_get("name").map_err(db)?,
                    home_branch_id: r
                        .try_get::<Option<Uuid>, _>("home_branch_id")
                        .map_err(db)?
                        .map(BranchId::from_uuid),
                    home_branch_name: r.try_get("home_branch_name").map_err(db)?,
                    status: parse(r, "status")?,
                    status_reason: r.try_get("status_reason").map_err(db)?,
                    figures: figures_row(r)?,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
        let next_cursor = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|i| i.customer_id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn customers_by_code(
        &self,
        organization: OrganizationId,
        codes: &[String],
    ) -> AppResult<Vec<CustomerRef>> {
        if codes.is_empty() {
            return Ok(Vec::new());
        }
        let lower: Vec<String> = codes.iter().map(|c| c.trim().to_lowercase()).collect();
        let rows = sqlx::query(
            "SELECT c.id, c.code, c.legacy_code, c.name,
                    EXISTS (SELECT 1 FROM finance_open_items o
                            JOIN finance_accounts a ON a.id = o.account_id
                            WHERE o.organization_id = c.organization_id
                              AND o.customer_id = c.id AND a.kind::text = 'receivable')
                        AS on_ledger
             FROM customers c
             WHERE c.organization_id = $1
               AND (lower(c.code) = ANY($2) OR lower(c.legacy_code) = ANY($2))",
        )
        .bind(organization.as_uuid())
        .bind(&lower)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(CustomerRef {
                    id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                    code: r.try_get("code").map_err(db)?,
                    legacy_code: r.try_get("legacy_code").map_err(db)?,
                    name: r.try_get("name").map_err(db)?,
                    on_ledger: r.try_get("on_ledger").map_err(db)?,
                })
            })
            .collect()
    }

    async fn save_balance_upload(
        &self,
        meta: &CommandMeta,
        run: &NewBalanceUpload,
    ) -> AppResult<BalanceUploadRun> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let id = BalanceUploadRunId::new();
        let total = u32::try_from(run.rows.len()).unwrap_or(u32::MAX);
        let ok = u32::try_from(
            run.rows
                .iter()
                .filter(|r| r.status == UploadRowStatus::Ok)
                .count(),
        )
        .unwrap_or(u32::MAX);
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query(
            "INSERT INTO balance_upload_runs (id, organization_id, file_name, file_sha256, sheet,
                 columns, rows, total_rows, ok_rows, error_rows, checked_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(&run.file_name)
        .bind(&run.file_sha256)
        .bind(&run.sheet)
        .bind(serde_json::to_value(&run.columns).map_err(AppError::internal)?)
        .bind(serde_json::to_value(&run.rows).map_err(AppError::internal)?)
        .bind(n(total)?)
        .bind(n(ok)?)
        .bind(n(total - ok)?)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "customers.balance_upload_checked",
                object_type: "balance_upload_run",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"file_name": run.file_name, "file_sha256": run.file_sha256,
                                "total": total, "ok": ok}),
            },
        )
        .await?;
        let saved = load_upload(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("balance upload vanished"))?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }

    async fn get_balance_upload(
        &self,
        organization: OrganizationId,
        id: BalanceUploadRunId,
    ) -> AppResult<Option<BalanceUploadRun>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_upload(&mut conn, organization, id, false).await
    }

    async fn list_balance_uploads(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> AppResult<Paged<BalanceUploadRun>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{UPLOAD_SELECT}
             WHERE r.organization_id = $1 AND ($2::uuid IS NULL OR r.id < $2)
             ORDER BY r.id DESC LIMIT $3"
        )))
        .bind(organization.as_uuid())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|r| upload_row(r, false))
            .collect::<AppResult<Vec<_>>>()?;
        let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
        let next_cursor = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|i| i.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn apply_balance_upload(
        &self,
        meta: &CommandMeta,
        id: BalanceUploadRunId,
        balances: &[NewBalance],
    ) -> AppResult<BalanceUploadRun> {
        const SCOPE: &str = "customers.balance_upload.apply";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(id) = claim::<BalanceUploadRunId>(&mut tx, meta, SCOPE).await? {
            return load_upload(&mut tx, org, id, false)
                .await?
                .ok_or_else(|| AppError::internal("replayed balance upload vanished"));
        }
        let run = load_upload(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("balance upload"))?;
        if run.status == UploadRunStatus::Applied {
            complete(&mut tx, meta, SCOPE, &id).await?;
            tx.commit().await.map_err(db)?;
            return Ok(run);
        }
        let applied: Option<(String,)> = sqlx::query_as(
            "SELECT file_name FROM balance_upload_runs
             WHERE organization_id = $1 AND file_sha256 = $2 AND status = 'applied'",
        )
        .bind(org.as_uuid())
        .bind(&run.file_sha256)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        if let Some((name,)) = applied {
            return Err(AppError::Duplicate {
                code: "FILE_ALREADY_IMPORTED",
                message: format!(
                    "this file was already uploaded (as {name}); no balance was recorded"
                ),
            });
        }
        for b in balances {
            insert_balance(&mut tx, meta, b, Some(id)).await?;
        }
        sqlx::query(
            "UPDATE balance_upload_runs
             SET status = 'applied', applied_by = $3, applied_at = now(), applied_rows = $4
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(user.as_uuid())
        .bind(n(u32::try_from(balances.len()).unwrap_or(u32::MAX))?)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "customers.balance_upload_applied",
                object_type: "balance_upload_run",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"file_name": run.file_name, "applied": balances.len()}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &id).await?;
        let after = load_upload(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("balance upload vanished"))?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }
}
