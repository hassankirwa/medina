//! Supplier list import runs (`list_import_runs`, kind `suppliers`): a checked file kept with
//! its rows, and its application in one transaction.

use std::collections::BTreeMap;

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::customer_import::{ImportColumn, ImportCounts, ImportRunStatus};
use medina_application::ports::procurement::NewSupplier;
use medina_application::ports::supplier_import::{
    ImportedSupplier, KnownSupplier, NewSupplierImport, SupplierApplyAction, SupplierImportRow,
    SupplierImportRun, SupplierImportStore, SupplierImportSummary, SupplierRowOutcome,
};
use medina_application::{AppError, AppResult};
use medina_domain::organization::Code;
use medina_domain::sales::customers::name_key;
use medina_domain::shared::ids::{ListImportRunId, OrganizationId, SupplierId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::customer_import::{actor, counts, n, status};
use super::procurement::insert_supplier;
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, constraint, db};

const KIND: &str = "suppliers";

const SUMMARY_COLUMNS: &str = "r.id, r.file_name, r.status::text AS status, r.total_rows,
        r.ok_rows, r.duplicate_rows, r.existing_rows, r.error_rows, r.created_rows,
        r.skipped_rows, r.checked_at, r.applied_at,
        c.display_name AS checked_by_name, a.display_name AS applied_by_name";

const RUN_FROM: &str = "FROM list_import_runs r
    JOIN users c ON c.id = r.checked_by
    LEFT JOIN users a ON a.id = r.applied_by";

fn already_imported(file: &str) -> AppError {
    AppError::Duplicate {
        code: "FILE_ALREADY_IMPORTED",
        message: format!("this file was already imported{file}; nothing was created"),
    }
}

fn summary(r: &PgRow) -> AppResult<SupplierImportSummary> {
    Ok(SupplierImportSummary {
        id: ListImportRunId::from_uuid(r.try_get("id").map_err(db)?),
        file_name: r.try_get("file_name").map_err(db)?,
        status: status(r)?,
        counts: counts(r)?,
        checked_by_name: r.try_get("checked_by_name").map_err(db)?,
        checked_at: r.try_get("checked_at").map_err(db)?,
        applied_by_name: r.try_get("applied_by_name").map_err(db)?,
        applied_at: r.try_get("applied_at").map_err(db)?,
    })
}

fn run_row(r: &PgRow) -> AppResult<SupplierImportRun> {
    let columns: serde_json::Value = r.try_get("columns").map_err(db)?;
    let rows: serde_json::Value = r.try_get("rows").map_err(db)?;
    let s = summary(r)?;
    Ok(SupplierImportRun {
        id: s.id,
        file_name: s.file_name,
        file_sha256: r.try_get("file_sha256").map_err(db)?,
        sheet: r.try_get("sheet").map_err(db)?,
        status: s.status,
        columns: serde_json::from_value::<Vec<ImportColumn>>(columns)
            .map_err(AppError::internal)?,
        rows: serde_json::from_value::<Vec<SupplierImportRow>>(rows).map_err(AppError::internal)?,
        counts: s.counts,
        checked_by_name: s.checked_by_name,
        checked_at: s.checked_at,
        applied_by_name: s.applied_by_name,
        applied_at: s.applied_at,
    })
}

async fn load_run(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: ListImportRunId,
    lock: bool,
) -> AppResult<Option<SupplierImportRun>> {
    let lock = if lock { " FOR UPDATE OF r" } else { "" };
    let sql = format!(
        "SELECT {SUMMARY_COLUMNS}, r.file_sha256, r.sheet, r.columns, r.rows {RUN_FROM}
         WHERE r.organization_id = $1 AND r.kind = $2 AND r.id = $3{lock}"
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(org.as_uuid())
        .bind(KIND)
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(run_row)
        .transpose()
}

/// The next free `SUP-0001`, after the highest such code in use. The caller holds the
/// organization's supplier import lock.
async fn next_code(conn: &mut PgConnection, org: OrganizationId) -> AppResult<Code> {
    let next: i64 = sqlx::query_scalar(
        "SELECT COALESCE(max(substring(code FROM 5)::bigint), 0) + 1 FROM suppliers
         WHERE organization_id = $1 AND code ~ '^SUP-[0-9]{1,9}$'",
    )
    .bind(org.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    Code::parse("code", &format!("SUP-{next:04}")).map_err(AppError::internal)
}

/// Suppliers added after `known` was read (another import, or by hand): name key to code.
async fn added_since(
    conn: &mut PgConnection,
    org: OrganizationId,
    known: &[KnownSupplier],
) -> AppResult<BTreeMap<String, String>> {
    let ids: Vec<Uuid> = known.iter().map(|k| k.id.as_uuid()).collect();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, code FROM suppliers WHERE organization_id = $1 AND id <> ALL($2)",
    )
    .bind(org.as_uuid())
    .bind(ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .map(|(name, code)| (name_key(&name), code))
        .filter(|(key, _)| !key.is_empty())
        .collect())
}

/// Creates one row's supplier, or says why not.
async fn create(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    id: ListImportRunId,
    since: &BTreeMap<String, String>,
    s: &ImportedSupplier,
) -> AppResult<SupplierRowOutcome> {
    let org = meta.organization_id;
    if let Some(code) = since.get(&name_key(&s.name)) {
        return Ok(SupplierRowOutcome::Skipped {
            reason: format!("{code}, added since the check, has the same name"),
        });
    }
    let code = match &s.code {
        Some(code) => {
            let taken: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM suppliers WHERE organization_id = $1 AND code = $2)",
            )
            .bind(org.as_uuid())
            .bind(code.as_str())
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
            if taken {
                return Ok(SupplierRowOutcome::Skipped {
                    reason: format!("already in Medina as {}", code.as_str()),
                });
            }
            code.clone()
        }
        None => next_code(&mut *conn, org).await?,
    };
    let new = NewSupplier {
        code,
        name: s.name.clone(),
        payment_terms_days: s.payment_terms_days,
        synthetic: false,
        contacts: s.contacts.clone(),
    };
    let supplier = insert_supplier(conn, meta, &new, s.active, Some(id.as_uuid())).await?;
    Ok(SupplierRowOutcome::Created {
        supplier_id: supplier.id,
        code: supplier.code,
    })
}

impl SupplierImportStore for PgDirectory {
    async fn known_suppliers(&self, organization: OrganizationId) -> AppResult<Vec<KnownSupplier>> {
        sqlx::query("SELECT id, code, name FROM suppliers WHERE organization_id = $1 ORDER BY code")
            .bind(organization.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db)?
            .iter()
            .map(|r| {
                Ok(KnownSupplier {
                    id: SupplierId::from_uuid(r.try_get("id").map_err(db)?),
                    code: r.try_get("code").map_err(db)?,
                    name: r.try_get("name").map_err(db)?,
                })
            })
            .collect()
    }

    async fn save_supplier_import(
        &self,
        meta: &CommandMeta,
        run: &NewSupplierImport,
    ) -> AppResult<SupplierImportRun> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let id = ListImportRunId::new();
        let c = ImportCounts::of_statuses(run.rows.iter().map(|r| r.status));
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query(
            "INSERT INTO list_import_runs (id, organization_id, kind, file_name, file_sha256,
                 sheet, columns, rows, total_rows, ok_rows, duplicate_rows, existing_rows,
                 error_rows, checked_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(KIND)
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
                action: "procurement.supplier.import_checked",
                object_type: "list_import_run",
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

    async fn get_supplier_import(
        &self,
        organization: OrganizationId,
        id: ListImportRunId,
    ) -> AppResult<Option<SupplierImportRun>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_run(&mut conn, organization, id, false).await
    }

    async fn list_supplier_imports(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> AppResult<Paged<SupplierImportSummary>> {
        let sql = format!(
            "SELECT {SUMMARY_COLUMNS} {RUN_FROM}
             WHERE r.organization_id = $1 AND r.kind = $2 AND ($3::uuid IS NULL OR r.id < $3)
             ORDER BY r.id DESC LIMIT $4"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(organization.as_uuid())
            .bind(KIND)
            .bind(page.after)
            .bind(i64::from(page.limit) + 1)
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
        let items = rows
            .iter()
            .take(limit)
            .map(summary)
            .collect::<AppResult<Vec<_>>>()?;
        let next_cursor = (rows.len() > limit)
            .then(|| items.last().map(|i| i.id.as_uuid()))
            .flatten();
        Ok(Paged { items, next_cursor })
    }

    async fn apply_supplier_import(
        &self,
        meta: &CommandMeta,
        id: ListImportRunId,
        known: &[KnownSupplier],
        actions: &[SupplierApplyAction],
    ) -> AppResult<SupplierImportRun> {
        const SCOPE: &str = "procurement.supplier.import.apply";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(run) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(run);
        }
        // One supplier import is applied at a time: the codes given stay in order.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("medina.supplier_import:{}", org.as_uuid()))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let mut run = load_run(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("supplier import"))?;
        if run.status == ImportRunStatus::Applied {
            complete(&mut tx, meta, SCOPE, &run).await?;
            tx.commit().await.map_err(db)?;
            return Ok(run);
        }
        if actions.len() != run.rows.len() {
            return Err(AppError::internal("one action per row of the run"));
        }
        let applied: Option<String> = sqlx::query_scalar(
            "SELECT file_name FROM list_import_runs
             WHERE organization_id = $1 AND kind = $2 AND file_sha256 = $3
               AND status = 'applied'",
        )
        .bind(org.as_uuid())
        .bind(KIND)
        .bind(&run.file_sha256)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        if let Some(name) = applied {
            return Err(already_imported(&format!(" (as {name})")));
        }

        let since = added_since(&mut tx, org, known).await?;

        // Rows with a code of their own first, so a code given to another row is never one
        // the file uses further down.
        let mut created = 0u32;
        for given in [false, true] {
            for (row, action) in run.rows.iter_mut().zip(actions) {
                match action {
                    SupplierApplyAction::Create(s) if s.code.is_none() == given => {
                        let outcome = create(&mut tx, meta, id, &since, s).await?;
                        if matches!(outcome, SupplierRowOutcome::Created { .. }) {
                            created += 1;
                        }
                        row.outcome = Some(outcome);
                    }
                    SupplierApplyAction::Create(_) => {}
                    SupplierApplyAction::Skip { reason } => {
                        row.outcome = Some(SupplierRowOutcome::Skipped {
                            reason: reason.clone(),
                        });
                    }
                }
            }
        }
        let skipped = u32::try_from(run.rows.len()).map_err(AppError::internal)? - created;
        sqlx::query(
            "UPDATE list_import_runs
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
        .map_err(|e| match constraint(&e) {
            Some((_, name)) if name == "list_import_runs_file_once" => already_imported(""),
            _ => db(e),
        })?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.supplier.import_applied",
                object_type: "list_import_run",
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
