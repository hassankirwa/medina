//! Opening invoices in Postgres (plan `finance` phase 5.1; BD-59): the checked file kept whole,
//! its steps under a row lock, and applying it posts one entry per invoice through the ledger in
//! the same transaction that marks the file applied.

use std::collections::{BTreeMap, BTreeSet};

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::credit::{UploadColumn, UploadRowStatus};
use medina_application::ports::opening_invoices::{
    ImportStatus, ImportStep, NewImport, NewOpeningInvoice, OpeningCustomer, OpeningImport,
    OpeningInvoiceStore, OpeningRow,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{BranchId, CustomerId, OpeningImportId, OrganizationId, UserId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::finance::{parse_money, post_in, refused, user};
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

fn import_refused(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((state, c)) if state == UNIQUE_VIOLATION && c == "opening_imports_file_once" => {
            AppError::Duplicate {
                code: "FILE_ALREADY_IMPORTED",
                message: "this file was already applied".into(),
            }
        }
        Some((state, c)) if state == UNIQUE_VIOLATION && c == "opening_invoices_number_once" => {
            AppError::Duplicate {
                code: "INVOICE_ALREADY_IMPORTED",
                message: "an invoice in the file was brought in by another file: check the file \
                          again"
                    .into(),
            }
        }
        Some((_, c))
            if c == "opening_imports_four_eyes" || c == "opening_imports_reject_four_eyes" =>
        {
            AppError::SelfApproval
        }
        Some((_, c)) if c == "opening_imports_fixed" => {
            AppError::InvalidState("the file can't change in its current status".into())
        }
        _ => refused(e, "customer, branch or account"),
    }
}

fn count(r: &PgRow, column: &str) -> AppResult<u32> {
    let n: i32 = r.try_get(column).map_err(db)?;
    u32::try_from(n).map_err(AppError::internal)
}

fn n(v: usize) -> AppResult<i32> {
    i32::try_from(v).map_err(AppError::internal)
}

const SELECT: &str = "SELECT r.id, r.file_name, r.sheet, r.status::text AS status_text,
        r.columns, r.rows, r.total_rows, r.ok_rows, r.error_rows, r.applied_rows,
        r.total::text AS total_text, r.checked_by, r.checked_at, r.approved_by, r.approved_at,
        r.decision_comment, r.rejected_at, r.applied_at, r.version,
        c.display_name AS checked_by_name, a.display_name AS approved_by_name,
        x.display_name AS rejected_by_name, p.display_name AS applied_by_name
    FROM opening_invoice_imports r
    JOIN users c ON c.id = r.checked_by
    LEFT JOIN users a ON a.id = r.approved_by
    LEFT JOIN users x ON x.id = r.rejected_by
    LEFT JOIN users p ON p.id = r.applied_by";

fn import_row(r: &PgRow, with_rows: bool) -> AppResult<OpeningImport> {
    let status: String = r.try_get("status_text").map_err(db)?;
    let (columns, rows) = if with_rows {
        let columns: serde_json::Value = r.try_get("columns").map_err(db)?;
        let rows: serde_json::Value = r.try_get("rows").map_err(db)?;
        (
            serde_json::from_value::<Vec<UploadColumn>>(columns).map_err(AppError::internal)?,
            serde_json::from_value::<Vec<OpeningRow>>(rows).map_err(AppError::internal)?,
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let total: String = r.try_get("total_text").map_err(db)?;
    Ok(OpeningImport {
        id: OpeningImportId::from_uuid(r.try_get("id").map_err(db)?),
        file_name: r.try_get("file_name").map_err(db)?,
        sheet: r.try_get("sheet").map_err(db)?,
        status: ImportStatus::parse(&status)
            .ok_or_else(|| AppError::internal(format!("unknown import status {status}")))?,
        columns,
        rows,
        total_rows: count(r, "total_rows")?,
        ok_rows: count(r, "ok_rows")?,
        error_rows: count(r, "error_rows")?,
        applied_rows: r
            .try_get::<Option<i32>, _>("applied_rows")
            .map_err(db)?
            .map(|n| u32::try_from(n).map_err(AppError::internal))
            .transpose()?,
        total: parse_money(&total)?,
        checked_by: UserId::from_uuid(r.try_get("checked_by").map_err(db)?),
        checked_by_name: r.try_get("checked_by_name").map_err(db)?,
        checked_at: r.try_get("checked_at").map_err(db)?,
        approved_by: r
            .try_get::<Option<Uuid>, _>("approved_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        approved_by_name: r.try_get("approved_by_name").map_err(db)?,
        approved_at: r.try_get("approved_at").map_err(db)?,
        decision_comment: r.try_get("decision_comment").map_err(db)?,
        rejected_by_name: r.try_get("rejected_by_name").map_err(db)?,
        rejected_at: r.try_get("rejected_at").map_err(db)?,
        applied_by_name: r.try_get("applied_by_name").map_err(db)?,
        applied_at: r.try_get("applied_at").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
    })
}

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: OpeningImportId,
) -> AppResult<Option<OpeningImport>> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE r.organization_id = $1 AND r.id = $2"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .map(|r| import_row(&r, true))
    .transpose()
}

async fn must_load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: OpeningImportId,
) -> AppResult<OpeningImport> {
    load(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("opening invoice file"))
}

/// Locks the file and checks the version the caller read.
async fn lock(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: OpeningImportId,
    expected: i32,
) -> AppResult<ImportStatus> {
    let row = sqlx::query(
        "SELECT status::text AS status, version FROM opening_invoice_imports
         WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("opening invoice file"))?;
    check_version(row.try_get("version").map_err(db)?, expected)?;
    let status: String = row.try_get("status").map_err(db)?;
    ImportStatus::parse(&status)
        .ok_or_else(|| AppError::internal(format!("unknown import status {status}")))
}

fn wrong_status(status: ImportStatus, what: &str) -> AppError {
    AppError::InvalidState(format!("a {} file can't be {what}", status.as_str()))
}

async fn audit_import(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &'static str,
    id: OpeningImportId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "opening_invoice_import",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

impl OpeningInvoiceStore for PgDirectory {
    async fn opening_customers(
        &self,
        organization: OrganizationId,
        codes: &[String],
    ) -> AppResult<Vec<OpeningCustomer>> {
        let codes: Vec<String> = codes.iter().map(|c| c.trim().to_uppercase()).collect();
        sqlx::query(
            "SELECT c.id, c.code, c.legacy_code, c.name, c.home_branch_id, b.name AS branch_name,
                    CASE c.payment_terms WHEN 'cash' THEN 0 WHEN 'days7' THEN 7
                         WHEN 'days14' THEN 14 WHEN 'days30' THEN 30 ELSE 60 END AS terms_days
             FROM customers c
             LEFT JOIN branches b ON b.id = c.home_branch_id
             WHERE c.organization_id = $1
               AND (upper(c.code) = ANY($2) OR upper(btrim(c.legacy_code)) = ANY($2))",
        )
        .bind(organization.as_uuid())
        .bind(&codes)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            let branch: Option<Uuid> = r.try_get("home_branch_id").map_err(db)?;
            let branch_name: Option<String> = r.try_get("branch_name").map_err(db)?;
            let terms: i32 = r.try_get("terms_days").map_err(db)?;
            Ok(OpeningCustomer {
                id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                code: r.try_get("code").map_err(db)?,
                legacy_code: r.try_get("legacy_code").map_err(db)?,
                name: r.try_get("name").map_err(db)?,
                home_branch: branch
                    .zip(branch_name)
                    .map(|(id, name)| (BranchId::from_uuid(id), name)),
                terms_days: i64::from(terms),
            })
        })
        .collect()
    }

    async fn branches_by_code(
        &self,
        organization: OrganizationId,
    ) -> AppResult<BTreeMap<String, (BranchId, String)>> {
        sqlx::query("SELECT id, code, name FROM branches WHERE organization_id = $1 AND active")
            .bind(organization.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db)?
            .iter()
            .map(|r| {
                let code: String = r.try_get("code").map_err(db)?;
                Ok((
                    code.to_uppercase(),
                    (
                        BranchId::from_uuid(r.try_get("id").map_err(db)?),
                        r.try_get("name").map_err(db)?,
                    ),
                ))
            })
            .collect()
    }

    async fn imported_numbers(
        &self,
        organization: OrganizationId,
        numbers: &[String],
    ) -> AppResult<BTreeSet<String>> {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT upper(btrim(invoice_number)) FROM opening_invoices
             WHERE organization_id = $1 AND upper(btrim(invoice_number)) = ANY($2)",
        )
        .bind(organization.as_uuid())
        .bind(numbers)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        Ok(rows.into_iter().collect())
    }

    async fn save_import(
        &self,
        meta: &CommandMeta,
        import: &NewImport,
    ) -> AppResult<OpeningImport> {
        let checker = user(meta)?;
        let org = meta.organization_id;
        let id = OpeningImportId::new();
        let total = import.rows.len();
        let ok = import
            .rows
            .iter()
            .filter(|r| r.status == UploadRowStatus::Ok)
            .count();
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query(
            "INSERT INTO opening_invoice_imports (id, organization_id, file_name, file_sha256,
                 sheet, columns, rows, total_rows, ok_rows, error_rows, total, checked_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11::numeric, $12)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(&import.file_name)
        .bind(&import.file_sha256)
        .bind(&import.sheet)
        .bind(serde_json::to_value(&import.columns).map_err(AppError::internal)?)
        .bind(serde_json::to_value(&import.rows).map_err(AppError::internal)?)
        .bind(n(total)?)
        .bind(n(ok)?)
        .bind(n(total - ok)?)
        .bind(import.total.to_string())
        .bind(checker.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(import_refused)?;
        audit_import(
            &mut tx,
            meta,
            "finance.opening_import_checked",
            id,
            None,
            json!({"file_name": import.file_name, "file_sha256": import.file_sha256,
                   "rows": total, "ok": ok, "total": import.total.to_string()}),
        )
        .await?;
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(import_refused)?;
        Ok(saved)
    }

    async fn step_import(
        &self,
        meta: &CommandMeta,
        id: OpeningImportId,
        expected_version: i32,
        step: ImportStep<'_>,
    ) -> AppResult<OpeningImport> {
        let org = meta.organization_id;
        let scope = match step {
            ImportStep::Approve { .. } => "finance.opening_import.approve",
            ImportStep::Reject { .. } => "finance.opening_import.reject",
        };
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<OpeningImportId>(&mut tx, meta, scope).await? {
            let actor = user(meta)?;
            let status = lock(&mut tx, org, id, expected_version).await?;
            match step {
                ImportStep::Approve { comment } => {
                    if status != ImportStatus::Checked {
                        return Err(wrong_status(status, "approved"));
                    }
                    sqlx::query(
                        "UPDATE opening_invoice_imports
                         SET status = 'approved', approved_by = $2, approved_at = now(),
                             decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(actor.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(import_refused)?;
                    audit_import(
                        &mut tx,
                        meta,
                        "finance.opening_import_approved",
                        id,
                        comment,
                        json!({"status": "approved"}),
                    )
                    .await?;
                }
                ImportStep::Reject { comment } => {
                    if status != ImportStatus::Checked {
                        return Err(wrong_status(status, "sent back"));
                    }
                    sqlx::query(
                        "UPDATE opening_invoice_imports
                         SET status = 'rejected', rejected_by = $2, rejected_at = now(),
                             decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(actor.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(import_refused)?;
                    audit_import(
                        &mut tx,
                        meta,
                        "finance.opening_import_rejected",
                        id,
                        Some(comment),
                        json!({"status": "rejected"}),
                    )
                    .await?;
                }
            }
            complete(&mut tx, meta, scope, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(import_refused)?;
        Ok(saved)
    }

    async fn apply_import(
        &self,
        meta: &CommandMeta,
        id: OpeningImportId,
        expected_version: i32,
        invoices: Option<&[NewOpeningInvoice]>,
    ) -> AppResult<OpeningImport> {
        const SCOPE: &str = "finance.opening_import.apply";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<OpeningImportId>(&mut tx, meta, SCOPE).await? {
            let actor = user(meta)?;
            let status = lock(&mut tx, org, id, expected_version).await?;
            if status != ImportStatus::Approved {
                return Err(wrong_status(status, "applied"));
            }
            let invoices = invoices.ok_or_else(|| wrong_status(status, "applied"))?;
            let mut total = Money::ZERO;
            for inv in invoices {
                let entry = post_in(&mut tx, meta, &inv.entry, None).await?;
                sqlx::query(
                    "INSERT INTO opening_invoices (id, organization_id, import_id, row_no,
                         customer_id, branch_id, invoice_number, invoice_date, due_date, amount,
                         entry_id)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10::numeric, $11)",
                )
                .bind(inv.id.as_uuid())
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(i32::try_from(inv.row).map_err(AppError::internal)?)
                .bind(inv.customer.as_uuid())
                .bind(inv.branch.as_uuid())
                .bind(&inv.invoice_number)
                .bind(inv.invoice_date)
                .bind(inv.due_date)
                .bind(inv.amount.to_string())
                .bind(entry.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(import_refused)?;
                total = total
                    .checked_add(inv.amount)
                    .ok_or_else(|| AppError::internal("opening total out of range"))?;
            }
            sqlx::query(
                "UPDATE opening_invoice_imports
                 SET status = 'applied', applied_by = $2, applied_at = now(), applied_rows = $3,
                     version = version + 1
                 WHERE id = $1",
            )
            .bind(id.as_uuid())
            .bind(actor.as_uuid())
            .bind(n(invoices.len())?)
            .execute(&mut *tx)
            .await
            .map_err(import_refused)?;
            audit_import(
                &mut tx,
                meta,
                "finance.opening_import_applied",
                id,
                None,
                json!({"invoices": invoices.len(), "total": total.to_string()}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(import_refused)?;
        Ok(saved)
    }

    async fn get_import(
        &self,
        organization: OrganizationId,
        id: OpeningImportId,
    ) -> AppResult<Option<OpeningImport>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id).await
    }

    async fn list_imports(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> AppResult<Paged<OpeningImport>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT}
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
            .map(|r| import_row(r, false))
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
}
