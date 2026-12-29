//! The runs of every list import (`list_import_runs`): a checked file kept with its rows, the
//! history, and the start and end of applying one. Each kind does its own rows in between.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::customer_import::{ImportColumn, ImportCounts, ImportRunStatus};
use medina_application::ports::list_import::{ListRow, ListRun, ListRunSummary, NewListRun};
use medina_application::{AppError, AppResult};
use medina_domain::shared::ids::{ListImportRunId, OrganizationId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};

use super::customer_import::{actor, counts, n, status};
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, constraint, db};

/// What tells one kind of import from another.
pub(super) struct Kind {
    /// `list_import_runs.kind`.
    pub name: &'static str,
    /// For "not found".
    pub noun: &'static str,
    /// The idempotency scope of applying.
    pub scope: &'static str,
    pub checked: &'static str,
    pub applied: &'static str,
}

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

fn summary(r: &PgRow) -> AppResult<ListRunSummary> {
    Ok(ListRunSummary {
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

fn run_row<R: DeserializeOwned>(r: &PgRow) -> AppResult<ListRun<R>> {
    let columns: serde_json::Value = r.try_get("columns").map_err(db)?;
    let rows: serde_json::Value = r.try_get("rows").map_err(db)?;
    let s = summary(r)?;
    Ok(ListRun {
        id: s.id,
        file_name: s.file_name,
        file_sha256: r.try_get("file_sha256").map_err(db)?,
        sheet: r.try_get("sheet").map_err(db)?,
        status: s.status,
        columns: serde_json::from_value::<Vec<ImportColumn>>(columns)
            .map_err(AppError::internal)?,
        rows: serde_json::from_value::<Vec<R>>(rows).map_err(AppError::internal)?,
        counts: s.counts,
        checked_by_name: s.checked_by_name,
        checked_at: s.checked_at,
        applied_by_name: s.applied_by_name,
        applied_at: s.applied_at,
    })
}

pub(super) async fn load_run<R: DeserializeOwned>(
    conn: &mut PgConnection,
    org: OrganizationId,
    kind: &str,
    id: ListImportRunId,
    lock: bool,
) -> AppResult<Option<ListRun<R>>> {
    let lock = if lock { " FOR UPDATE OF r" } else { "" };
    let sql = format!(
        "SELECT {SUMMARY_COLUMNS}, r.file_sha256, r.sheet, r.columns, r.rows {RUN_FROM}
         WHERE r.organization_id = $1 AND r.kind = $2 AND r.id = $3{lock}"
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(org.as_uuid())
        .bind(kind)
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(run_row)
        .transpose()
}

/// Keeps a checked file.
pub(super) async fn save<R: ListRow + Serialize + DeserializeOwned>(
    pool: &PgPool,
    meta: &CommandMeta,
    kind: &Kind,
    run: &NewListRun<R>,
) -> AppResult<ListRun<R>> {
    let user = actor(meta)?;
    let org = meta.organization_id;
    let id = ListImportRunId::new();
    let c = ImportCounts::of_statuses(run.rows.iter().map(ListRow::status));
    let mut tx = pool.begin().await.map_err(db)?;
    sqlx::query(
        "INSERT INTO list_import_runs (id, organization_id, kind, file_name, file_sha256,
             sheet, columns, rows, total_rows, ok_rows, duplicate_rows, existing_rows,
             error_rows, checked_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(id.as_uuid())
    .bind(org.as_uuid())
    .bind(kind.name)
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
            action: kind.checked,
            object_type: "list_import_run",
            object_id: Some(id.as_uuid()),
            reason: None,
            changes: json!({"file_name": run.file_name, "file_sha256": run.file_sha256,
                            "counts": c}),
        },
    )
    .await?;
    let saved = load_run(&mut tx, org, kind.name, id, false)
        .await?
        .ok_or_else(|| AppError::internal("import run vanished"))?;
    tx.commit().await.map_err(db)?;
    Ok(saved)
}

pub(super) async fn list(
    pool: &PgPool,
    organization: OrganizationId,
    kind: &Kind,
    page: Page,
) -> AppResult<Paged<ListRunSummary>> {
    let sql = format!(
        "SELECT {SUMMARY_COLUMNS} {RUN_FROM}
         WHERE r.organization_id = $1 AND r.kind = $2 AND ($3::uuid IS NULL OR r.id < $3)
         ORDER BY r.id DESC LIMIT $4"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(organization.as_uuid())
        .bind(kind.name)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(pool)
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

pub(super) enum Begin<R> {
    /// Nothing to do: the answer of an earlier request, or a run applied before.
    Done(ListRun<R>),
    Apply(ListRun<R>),
}

/// Starts applying a run of `rows` actions: replays a repeated request, lets one import of the
/// kind apply at a time, and refuses a file already applied.
pub(super) async fn begin<R: Serialize + DeserializeOwned>(
    tx: &mut PgConnection,
    meta: &CommandMeta,
    kind: &Kind,
    id: ListImportRunId,
    actions: usize,
) -> AppResult<Begin<R>> {
    let org = meta.organization_id;
    if let Claim::Replay(run) = claim(&mut *tx, meta, kind.scope).await? {
        return Ok(Begin::Done(run));
    }
    // One at a time: codes given stay in order, and two files cannot add the same record.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!(
            "medina.list_import:{}:{}",
            kind.name,
            org.as_uuid()
        ))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let run: ListRun<R> = load_run(&mut *tx, org, kind.name, id, true)
        .await?
        .ok_or(AppError::NotFound(kind.noun))?;
    if run.status == ImportRunStatus::Applied {
        complete(&mut *tx, meta, kind.scope, &run).await?;
        return Ok(Begin::Done(run));
    }
    if actions != run.rows.len() {
        return Err(AppError::internal("one action per row of the run"));
    }
    let applied: Option<String> = sqlx::query_scalar(
        "SELECT file_name FROM list_import_runs
         WHERE organization_id = $1 AND kind = $2 AND file_sha256 = $3
           AND status = 'applied'",
    )
    .bind(org.as_uuid())
    .bind(kind.name)
    .bind(&run.file_sha256)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    if let Some(name) = applied {
        return Err(already_imported(&format!(" (as {name})")));
    }
    Ok(Begin::Apply(run))
}

/// Ends applying: keeps what became of each row, and the counts.
pub(super) async fn finish<R: Serialize + DeserializeOwned>(
    tx: &mut PgConnection,
    meta: &CommandMeta,
    kind: &Kind,
    run: &ListRun<R>,
    created: u32,
) -> AppResult<ListRun<R>> {
    let user = actor(meta)?;
    let org = meta.organization_id;
    let skipped = u32::try_from(run.rows.len()).map_err(AppError::internal)? - created;
    sqlx::query(
        "UPDATE list_import_runs
         SET status = 'applied', rows = $3, created_rows = $4, skipped_rows = $5,
             applied_by = $6, applied_at = now()
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(org.as_uuid())
    .bind(run.id.as_uuid())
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
        &mut *tx,
        meta,
        AuditEntry {
            action: kind.applied,
            object_type: "list_import_run",
            object_id: Some(run.id.as_uuid()),
            reason: None,
            changes: json!({"file_name": run.file_name, "created": created,
                            "skipped": skipped}),
        },
    )
    .await?;
    let applied = load_run(&mut *tx, org, kind.name, run.id, false)
        .await?
        .ok_or_else(|| AppError::internal("import run vanished"))?;
    complete(&mut *tx, meta, kind.scope, &applied).await?;
    Ok(applied)
}
