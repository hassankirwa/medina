//! Staged import files (increment 2d.R2, ADR 0011). Migration 20261123000002 keeps rows
//! append-only and a run's file fixed.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::imports::{
    ImportKind, ImportRow, ImportRows, ImportRun, ImportRunStatus, ImportStore, NewImportRun,
    RowPage, Staged,
};
use medina_application::{AppError, AppResult};
use medina_domain::shared::ids::{ImportRunId, OrganizationId, UserId};
use serde_json::json;
use sqlx::Row;
use sqlx::postgres::PgRow;

use super::PgDirectory;
use super::support::{AuditEntry, audit_meta, db};

const RUN_COLUMNS: &str = "id, kind::text AS kind, file_name, sha256, size_bytes, header, \
     row_count, status::text AS status, version, created_by, created_at";

fn run_row(row: &PgRow) -> AppResult<ImportRun> {
    let kind: String = row.try_get("kind").map_err(db)?;
    let status: String = row.try_get("status").map_err(db)?;
    let header: serde_json::Value = row.try_get("header").map_err(db)?;
    Ok(ImportRun {
        id: ImportRunId::from_uuid(row.try_get("id").map_err(db)?),
        kind: ImportKind::parse(&kind)
            .ok_or_else(|| AppError::internal(format!("unknown import kind {kind}")))?,
        file_name: row.try_get("file_name").map_err(db)?,
        sha256: row.try_get("sha256").map_err(db)?,
        size_bytes: row.try_get("size_bytes").map_err(db)?,
        header: serde_json::from_value(header).map_err(AppError::internal)?,
        row_count: row.try_get("row_count").map_err(db)?,
        status: ImportRunStatus::parse(&status)
            .ok_or_else(|| AppError::internal(format!("unknown import status {status}")))?,
        version: row.try_get("version").map_err(db)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
    })
}

impl ImportStore for PgDirectory {
    async fn stage(&self, meta: &CommandMeta, run: &NewImportRun) -> AppResult<Staged> {
        // Drafts made from these rows need a maker, so an import is always someone's.
        let user = meta
            .actor
            .user_id()
            .ok_or_else(|| AppError::internal("an import is staged by a user"))?;
        let org = meta.organization_id.as_uuid();
        let row_count = i32::try_from(run.rows.len()).map_err(AppError::internal)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        // A second caller with the same file waits here for the first to commit, then finds
        // its run below.
        let inserted = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO import_runs
                (id, organization_id, kind, file_name, sha256, size_bytes, header, row_count,
                 created_by)
             VALUES ($1, $2, $3::import_kind, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (organization_id, kind, sha256) DO NOTHING
             RETURNING {RUN_COLUMNS}"
        )))
        .bind(ImportRunId::new().as_uuid())
        .bind(org)
        .bind(run.kind.as_str())
        .bind(&run.file_name)
        .bind(&run.sha256)
        .bind(run.size_bytes)
        .bind(json!(run.header))
        .bind(row_count)
        .bind(user.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;

        let Some(inserted) = inserted else {
            let existing = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {RUN_COLUMNS} FROM import_runs
                 WHERE organization_id = $1 AND kind = $2::import_kind AND sha256 = $3"
            )))
            .bind(org)
            .bind(run.kind.as_str())
            .bind(&run.sha256)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            tx.commit().await.map_err(db)?;
            return Ok(Staged {
                run: run_row(&existing)?,
                created: false,
            });
        };
        let staged = run_row(&inserted)?;

        let rows: Vec<serde_json::Value> = run
            .rows
            .iter()
            .map(|r| json!({ "n": r.row_number, "line": r.line, "cells": r.cells }))
            .collect();
        sqlx::query(
            "INSERT INTO import_rows (organization_id, run_id, row_number, line, raw_cells)
             SELECT $1, $2, (r->>'n')::int, (r->>'line')::int, r->'cells'
             FROM jsonb_array_elements($3) AS r",
        )
        .bind(org)
        .bind(staged.id.as_uuid())
        .bind(serde_json::Value::Array(rows))
        .execute(&mut *tx)
        .await
        .map_err(db)?;

        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "imports.run.staged",
                object_type: "import_run",
                object_id: Some(staged.id.as_uuid()),
                reason: None,
                changes: json!({
                    "kind": staged.kind,
                    "file_name": staged.file_name,
                    "sha256": staged.sha256,
                    "size_bytes": staged.size_bytes,
                    "row_count": staged.row_count,
                }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(Staged {
            run: staged,
            created: true,
        })
    }

    async fn get_run(&self, org: OrganizationId, run: ImportRunId) -> AppResult<Option<ImportRun>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {RUN_COLUMNS} FROM import_runs WHERE organization_id = $1 AND id = $2"
        )))
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.as_ref().map(run_row).transpose()
    }

    async fn list_runs(&self, org: OrganizationId, page: Page) -> AppResult<Paged<ImportRun>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {RUN_COLUMNS} FROM import_runs
             WHERE organization_id = $1 AND ($2::uuid IS NULL OR id < $2)
             ORDER BY id DESC LIMIT $3"
        )))
        .bind(org.as_uuid())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows.iter().map(run_row).collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        let next_cursor = if more {
            items.last().map(|r| r.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn list_rows(
        &self,
        org: OrganizationId,
        run: ImportRunId,
        page: RowPage,
    ) -> AppResult<Option<ImportRows>> {
        if self.get_run(org, run).await?.is_none() {
            return Ok(None);
        }
        let rows = sqlx::query(
            "SELECT row_number, line, raw_cells FROM import_rows
             WHERE organization_id = $1 AND run_id = $2 AND row_number > $3
             ORDER BY row_number LIMIT $4",
        )
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .bind(page.after.unwrap_or(0))
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|row| {
                let cells: serde_json::Value = row.try_get("raw_cells").map_err(db)?;
                Ok(ImportRow {
                    row_number: row.try_get("row_number").map_err(db)?,
                    line: row.try_get("line").map_err(db)?,
                    cells: serde_json::from_value(cells).map_err(AppError::internal)?,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        let next_after = if more {
            items.last().map(|r| r.row_number)
        } else {
            None
        };
        Ok(Some(ImportRows { items, next_after }))
    }
}
