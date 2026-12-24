//! Each branch's own M-Pesa till and Gulf account (migration
//! `20261226000005_branch_payment_account_rows`).

use std::str::FromStr;

use medina_application::context::CommandMeta;
use medina_application::ports::payment_accounts::{
    AccountChange, AccountHistoryEntry, BranchAccountRecord, PaymentAccountStore,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::payment_accounts::{
    PaymentAccount, PaymentAccountKind, PaymentAccounts,
};
use medina_domain::shared::ids::{BranchId, OrganizationId, UserId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{AuditEntry, UNIQUE_VIOLATION, audit_meta, check_version, constraint, db};

const SELECT: &str = "SELECT a.branch_id, b.code AS branch_code, b.name AS branch_name, a.kind,
        a.label, a.number, a.paybill, a.active, a.start_date, a.version, a.updated_by,
        a.updated_at
     FROM branch_payment_accounts a
     JOIN branches b ON b.organization_id = a.organization_id AND b.id = a.branch_id
     WHERE a.organization_id = $1";

fn kind_of(raw: &str) -> AppResult<PaymentAccountKind> {
    PaymentAccountKind::from_str(raw)
        .map_err(|_| AppError::internal(format!("unknown payment account kind {raw}")))
}

fn record(r: &PgRow) -> AppResult<BranchAccountRecord> {
    let kind: String = r.try_get("kind").map_err(db)?;
    Ok(BranchAccountRecord {
        branch_code: r.try_get("branch_code").map_err(db)?,
        branch_name: r.try_get("branch_name").map_err(db)?,
        account: PaymentAccount {
            branch_id: r.try_get("branch_id").map_err(db)?,
            kind: kind_of(&kind)?,
            label: r.try_get("label").map_err(db)?,
            number: r.try_get("number").map_err(db)?,
            paybill: r.try_get("paybill").map_err(db)?,
            active: r.try_get("active").map_err(db)?,
            start_date: r.try_get("start_date").map_err(db)?,
        },
        version: r.try_get("version").map_err(db)?,
        updated_by: r
            .try_get::<Option<Uuid>, _>("updated_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        updated_at: r.try_get("updated_at").map_err(db)?,
    })
}

/// Every branch's accounts, by branch code then kind.
pub(crate) async fn records_in(
    conn: &mut PgConnection,
    organization: OrganizationId,
) -> AppResult<Vec<BranchAccountRecord>> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY b.code, a.kind"
    )))
    .bind(organization.as_uuid())
    .fetch_all(conn)
    .await
    .map_err(db)?
    .iter()
    .map(record)
    .collect()
}

fn store_db(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((c, n)) if c == UNIQUE_VIOLATION && n == "branch_payment_accounts_number_once" => {
            AppError::Duplicate {
                code: "DUPLICATE_ACCOUNT_NUMBER",
                message: "another branch already has this number: money would go to the wrong \
                          branch"
                    .into(),
            }
        }
        _ => db(e),
    }
}

impl PaymentAccountStore for PgDirectory {
    async fn payment_accounts(&self, organization: OrganizationId) -> AppResult<PaymentAccounts> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        Ok(PaymentAccounts {
            accounts: records_in(&mut conn, organization)
                .await?
                .into_iter()
                .map(|r| r.account)
                .collect(),
        })
    }

    async fn branch_account_records(
        &self,
        organization: OrganizationId,
    ) -> AppResult<Vec<BranchAccountRecord>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        records_in(&mut conn, organization).await
    }

    async fn update_branch_account(
        &self,
        meta: &CommandMeta,
        account: &PaymentAccount,
        expected_version: i32,
        changes: &[AccountChange],
        reason: &str,
    ) -> AppResult<BranchAccountRecord> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let org = meta.organization_id.as_uuid();
        let current: Option<i32> = sqlx::query_scalar(
            "SELECT version FROM branch_payment_accounts
             WHERE organization_id = $1 AND branch_id = $2 AND kind = $3 FOR UPDATE",
        )
        .bind(org)
        .bind(account.branch_id)
        .bind(account.kind.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        check_version(
            current.ok_or(AppError::NotFound("payment account"))?,
            expected_version,
        )?;
        let user = meta.actor.user_id().map(|u| u.as_uuid());
        sqlx::query(
            "UPDATE branch_payment_accounts SET label = $4, number = $5, active = $6,
                 start_date = $7, version = version + 1, updated_by = $8, updated_at = now()
             WHERE organization_id = $1 AND branch_id = $2 AND kind = $3",
        )
        .bind(org)
        .bind(account.branch_id)
        .bind(account.kind.as_str())
        .bind(&account.label)
        .bind(&account.number)
        .bind(account.active)
        .bind(account.start_date)
        .bind(user)
        .execute(&mut *tx)
        .await
        .map_err(store_db)?;
        let changed_by = user.ok_or_else(|| AppError::internal("a change needs a person"))?;
        for c in changes {
            sqlx::query(
                "INSERT INTO branch_payment_account_history
                    (id, organization_id, branch_id, kind, field, old_value, new_value, reason,
                     changed_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(Uuid::now_v7())
            .bind(org)
            .bind(account.branch_id)
            .bind(account.kind.as_str())
            .bind(c.field)
            .bind(c.old_value.as_deref())
            .bind(c.new_value.as_deref())
            .bind(reason)
            .bind(changed_by)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "finance.payment_account.update",
                object_type: "branch",
                object_id: Some(account.branch_id),
                reason: Some(reason),
                changes: changes
                    .iter()
                    .map(|c| {
                        (
                            format!("{}.{}", account.kind.as_str(), c.field),
                            json!({"old": c.old_value, "new": c.new_value}),
                        )
                    })
                    .collect::<serde_json::Map<_, _>>()
                    .into(),
            },
        )
        .await?;
        let out = records_in(&mut tx, meta.organization_id)
            .await?
            .into_iter()
            .find(|r| r.account.branch_id == account.branch_id && r.account.kind == account.kind)
            .ok_or(AppError::NotFound("payment account"))?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn branch_account_history(
        &self,
        organization: OrganizationId,
        branch: Option<BranchId>,
        limit: i64,
    ) -> AppResult<Vec<AccountHistoryEntry>> {
        let rows = sqlx::query(
            "SELECT h.branch_id, b.name AS branch_name, h.kind, h.field, h.old_value,
                    h.new_value, h.reason, h.changed_by, u.display_name AS changed_by_name,
                    h.changed_at
             FROM branch_payment_account_history h
             JOIN branches b ON b.organization_id = h.organization_id AND b.id = h.branch_id
             LEFT JOIN users u ON u.id = h.changed_by
             WHERE h.organization_id = $1 AND ($2::uuid IS NULL OR h.branch_id = $2)
             ORDER BY h.changed_at DESC, h.id DESC LIMIT $3",
        )
        .bind(organization.as_uuid())
        .bind(branch.map(|b| b.as_uuid()))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let kind: String = r.try_get("kind").map_err(db)?;
                Ok(AccountHistoryEntry {
                    branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
                    branch_name: r.try_get("branch_name").map_err(db)?,
                    kind: kind_of(&kind)?,
                    field: r.try_get("field").map_err(db)?,
                    old_value: r.try_get("old_value").map_err(db)?,
                    new_value: r.try_get("new_value").map_err(db)?,
                    reason: r.try_get("reason").map_err(db)?,
                    changed_by: UserId::from_uuid(r.try_get("changed_by").map_err(db)?),
                    changed_by_name: r.try_get("changed_by_name").map_err(db)?,
                    changed_at: r.try_get("changed_at").map_err(db)?,
                })
            })
            .collect()
    }
}
