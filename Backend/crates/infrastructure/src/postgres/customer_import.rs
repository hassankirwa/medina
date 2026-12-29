//! Customer list import runs (plan `sales-customers`, phase 1b): a checked file kept with its
//! rows, and its application in one transaction.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::customer_import::{
    ApplyAction, CustomerImportRow, CustomerImportRun, CustomerImportStore, ExistingCustomer,
    ImportColumn, ImportCounts, ImportRunStatus, ImportRunSummary, NewImportRun, RowOutcome,
};
use medina_application::{AppError, AppResult};
use medina_domain::shared::ids::{CustomerId, CustomerImportRunId, OrganizationId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};

use super::PgDirectory;
use super::customers::{duplicates, insert_customer};
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, db};

const RUN_SELECT: &str =
    "SELECT r.id, r.file_name, r.file_sha256, r.sheet, r.status::text AS status,
        r.columns, r.rows, r.total_rows, r.ok_rows, r.duplicate_rows, r.existing_rows,
        r.error_rows, r.created_rows, r.skipped_rows, r.checked_at, r.applied_at,
        c.display_name AS checked_by_name, a.display_name AS applied_by_name
    FROM customer_import_runs r
    JOIN users c ON c.id = r.checked_by
    LEFT JOIN users a ON a.id = r.applied_by";

pub(super) fn status(r: &PgRow) -> AppResult<ImportRunStatus> {
    match r.try_get::<String, _>("status").map_err(db)?.as_str() {
        "checked" => Ok(ImportRunStatus::Checked),
        "applied" => Ok(ImportRunStatus::Applied),
        other => Err(AppError::internal(format!("unknown import status {other}"))),
    }
}

fn count(r: &PgRow, column: &str) -> AppResult<u32> {
    let n: i32 = r.try_get(column).map_err(db)?;
    u32::try_from(n).map_err(AppError::internal)
}

pub(super) fn counts(r: &PgRow) -> AppResult<ImportCounts> {
    let opt = |column: &str| -> AppResult<Option<u32>> {
        r.try_get::<Option<i32>, _>(column)
            .map_err(db)?
            .map(|n| u32::try_from(n).map_err(AppError::internal))
            .transpose()
    };
    Ok(ImportCounts {
        total: count(r, "total_rows")?,
        ok: count(r, "ok_rows")?,
        duplicate: count(r, "duplicate_rows")?,
        existing: count(r, "existing_rows")?,
        error: count(r, "error_rows")?,
        created: opt("created_rows")?,
        skipped: opt("skipped_rows")?,
    })
}

fn run_row(r: &PgRow) -> AppResult<CustomerImportRun> {
    let columns: serde_json::Value = r.try_get("columns").map_err(db)?;
    let rows: serde_json::Value = r.try_get("rows").map_err(db)?;
    Ok(CustomerImportRun {
        id: CustomerImportRunId::from_uuid(r.try_get("id").map_err(db)?),
        file_name: r.try_get("file_name").map_err(db)?,
        file_sha256: r.try_get("file_sha256").map_err(db)?,
        sheet: r.try_get("sheet").map_err(db)?,
        status: status(r)?,
        columns: serde_json::from_value::<Vec<ImportColumn>>(columns)
            .map_err(AppError::internal)?,
        rows: serde_json::from_value::<Vec<CustomerImportRow>>(rows).map_err(AppError::internal)?,
        counts: counts(r)?,
        checked_by_name: r.try_get("checked_by_name").map_err(db)?,
        checked_at: r.try_get("checked_at").map_err(db)?,
        applied_by_name: r.try_get("applied_by_name").map_err(db)?,
        applied_at: r.try_get("applied_at").map_err(db)?,
    })
}

async fn load_run(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CustomerImportRunId,
    lock: bool,
) -> AppResult<Option<CustomerImportRun>> {
    let sql = format!(
        "{RUN_SELECT} WHERE r.organization_id = $1 AND r.id = $2{}",
        if lock { " FOR UPDATE OF r" } else { "" }
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(run_row)
        .transpose()
}

pub(super) fn n(v: u32) -> AppResult<i32> {
    i32::try_from(v).map_err(AppError::internal)
}

pub(super) fn actor(meta: &CommandMeta) -> AppResult<uuid::Uuid> {
    meta.actor
        .user_id()
        .map(|u| u.as_uuid())
        .ok_or_else(|| AppError::Forbidden("imports are run by signed-in staff".into()))
}

impl CustomerImportStore for PgDirectory {
    async fn save_import_run(
        &self,
        meta: &CommandMeta,
        run: &NewImportRun,
    ) -> AppResult<CustomerImportRun> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let id = CustomerImportRunId::new();
        let c = ImportCounts::of(&run.rows);
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query(
            "INSERT INTO customer_import_runs (id, organization_id, file_name, file_sha256, sheet,
                 columns, rows, total_rows, ok_rows, duplicate_rows, existing_rows, error_rows,
                 checked_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(&run.file_name)
        .bind(&run.file_sha256)
        .bind(&run.sheet)
        .bind(serde_json::to_value(&run.columns).map_err(AppError::internal)?)
        .bind(serde_json::to_value(&run.rows).map_err(AppError::internal)?)
        .bind(n(c.total)?)
        .bind(n(c.ok)?)
        .bind(n(c.duplicate)?)
        .bind(n(c.existing)?)
        .bind(n(c.error)?)
        .bind(user)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "customers.import_checked",
                object_type: "customer_import_run",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"file_name": run.file_name, "file_sha256": run.file_sha256,
                                "counts": c}),
            },
        )
        .await?;
        let saved = load_run(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("import run vanished"))?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }

    async fn get_import_run(
        &self,
        organization: OrganizationId,
        id: CustomerImportRunId,
    ) -> AppResult<Option<CustomerImportRun>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_run(&mut conn, organization, id, false).await
    }

    async fn list_import_runs(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> AppResult<Paged<ImportRunSummary>> {
        let rows = sqlx::query(
            "SELECT r.id, r.file_name, r.status::text AS status, r.total_rows, r.ok_rows,
                    r.duplicate_rows, r.existing_rows, r.error_rows, r.created_rows,
                    r.skipped_rows, r.checked_at, r.applied_at,
                    c.display_name AS checked_by_name, a.display_name AS applied_by_name
             FROM customer_import_runs r
             JOIN users c ON c.id = r.checked_by
             LEFT JOIN users a ON a.id = r.applied_by
             WHERE r.organization_id = $1
               AND ($2::uuid IS NULL OR r.id < $2)
             ORDER BY r.id DESC LIMIT $3",
        )
        .bind(organization.as_uuid())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|r| {
                Ok(ImportRunSummary {
                    id: CustomerImportRunId::from_uuid(r.try_get("id").map_err(db)?),
                    file_name: r.try_get("file_name").map_err(db)?,
                    status: status(r)?,
                    counts: counts(r)?,
                    checked_by_name: r.try_get("checked_by_name").map_err(db)?,
                    checked_at: r.try_get("checked_at").map_err(db)?,
                    applied_by_name: r.try_get("applied_by_name").map_err(db)?,
                    applied_at: r.try_get("applied_at").map_err(db)?,
                })
            })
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

    async fn customers_by_legacy_code(
        &self,
        organization: OrganizationId,
        codes: &[String],
    ) -> AppResult<Vec<ExistingCustomer>> {
        if codes.is_empty() {
            return Ok(Vec::new());
        }
        let lower: Vec<String> = codes.iter().map(|c| c.to_lowercase()).collect();
        let rows = sqlx::query(
            "SELECT id, code, name, legacy_code FROM customers
             WHERE organization_id = $1 AND lower(legacy_code) = ANY($2)",
        )
        .bind(organization.as_uuid())
        .bind(&lower)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok(ExistingCustomer {
                    id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                    code: r.try_get("code").map_err(db)?,
                    name: r.try_get("name").map_err(db)?,
                    legacy_code: r.try_get("legacy_code").map_err(db)?,
                })
            })
            .collect()
    }

    async fn apply_import_run(
        &self,
        meta: &CommandMeta,
        id: CustomerImportRunId,
        actions: &[ApplyAction],
    ) -> AppResult<CustomerImportRun> {
        const SCOPE: &str = "customers.import.apply";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(run) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(run);
        }
        let mut run = load_run(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("customer import"))?;
        if run.status == ImportRunStatus::Applied {
            complete(&mut tx, meta, SCOPE, &run).await?;
            tx.commit().await.map_err(db)?;
            return Ok(run);
        }
        if actions.len() != run.rows.len() {
            return Err(AppError::internal("one action per row of the run"));
        }
        let applied: Option<(String,)> = sqlx::query_as(
            "SELECT file_name FROM customer_import_runs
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
                message: format!("this file was already imported (as {name}); nothing was created"),
            });
        }

        let mut created = 0u32;
        for (row, action) in run.rows.iter_mut().zip(actions) {
            row.outcome = Some(match action {
                ApplyAction::Skip { reason } => RowOutcome::Skipped {
                    reason: reason.clone(),
                },
                ApplyAction::Create { fields, probe } => {
                    let taken = match &fields.legacy_code {
                        Some(code) => sqlx::query_scalar::<_, String>(
                            "SELECT code FROM customers
                             WHERE organization_id = $1 AND lower(legacy_code) = lower($2)",
                        )
                        .bind(org.as_uuid())
                        .bind(code)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db)?,
                        None => None,
                    };
                    let found = match probe {
                        Some(p) if taken.is_none() => duplicates(&mut tx, org, p).await?,
                        _ => Vec::new(),
                    };
                    if let Some(code) = taken {
                        RowOutcome::Skipped {
                            reason: format!("already imported as {code}"),
                        }
                    } else if !found.is_empty() {
                        RowOutcome::Skipped {
                            reason: format!(
                                "may be {} (found when applying): import it on its own or add it by hand",
                                found
                                    .iter()
                                    .map(|c| c.code.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        }
                    } else {
                        let customer =
                            insert_customer(&mut tx, meta, fields, false, Some(id.as_uuid()))
                                .await?;
                        created += 1;
                        RowOutcome::Created {
                            customer_id: customer.id,
                            code: customer.code,
                        }
                    }
                }
            });
        }
        let total = u32::try_from(run.rows.len()).map_err(AppError::internal)?;
        let skipped = total - created;
        sqlx::query(
            "UPDATE customer_import_runs
             SET status = 'applied', rows = $3, created_rows = $4, skipped_rows = $5,
                 applied_by = $6, applied_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(serde_json::to_value(&run.rows).map_err(AppError::internal)?)
        .bind(n(created)?)
        .bind(n(skipped)?)
        .bind(user)
        .execute(&mut *tx)
        .await
        .map_err(|e| match super::support::constraint(&e) {
            Some((_, name)) if name == "customer_import_runs_file_once" => AppError::Duplicate {
                code: "FILE_ALREADY_IMPORTED",
                message: "this file was already imported; nothing was created".into(),
            },
            _ => db(e),
        })?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "customers.import_applied",
                object_type: "customer_import_run",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"file_name": run.file_name, "created": created,
                                "skipped": skipped}),
            },
        )
        .await?;
        let applied = load_run(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("import run vanished"))?;
        complete(&mut tx, meta, SCOPE, &applied).await?;
        tx.commit().await.map_err(db)?;
        Ok(applied)
    }
}
