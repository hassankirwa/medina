//! Organizations, branches and locations.

use medina_application::context::{Actor, CommandMeta};
use medina_application::ports::store::{
    Branch, BranchChanges, Location, NewBranch, NewLocation, Organization, OrganizationStore,
};
use medina_application::{AppError, AppResult};
use medina_domain::organization::{BranchKind, Code, LocationType};
use medina_domain::shared::ids::{BranchId, LocationId, OrganizationId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, FOREIGN_KEY_VIOLATION, UNIQUE_VIOLATION, audit, audit_meta, check_version,
    claim, complete, constraint, db,
};

macro_rules! branch_columns {
    () => {
        "id, code, name, kind::text AS kind, timezone, active, version, created_at, updated_at"
    };
}
macro_rules! location_columns {
    () => {
        "id, branch_id, parent_location_id, code, name, location_type::text AS location_type, active, version, created_at"
    };
}

fn branch_row(row: &PgRow) -> AppResult<Branch> {
    let kind: String = row.try_get("kind").map_err(db)?;
    Ok(Branch {
        id: BranchId::from_uuid(row.try_get("id").map_err(db)?),
        code: row.try_get("code").map_err(db)?,
        name: row.try_get("name").map_err(db)?,
        kind: kind.parse::<BranchKind>().map_err(AppError::internal)?,
        timezone: row.try_get("timezone").map_err(db)?,
        active: row.try_get("active").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
        created_at: row.try_get("created_at").map_err(db)?,
        updated_at: row.try_get("updated_at").map_err(db)?,
    })
}

fn location_row(row: &PgRow) -> AppResult<Location> {
    let location_type: String = row.try_get("location_type").map_err(db)?;
    let parent: Option<uuid::Uuid> = row.try_get("parent_location_id").map_err(db)?;
    Ok(Location {
        id: LocationId::from_uuid(row.try_get("id").map_err(db)?),
        branch_id: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
        parent_location_id: parent.map(LocationId::from_uuid),
        code: row.try_get("code").map_err(db)?,
        name: row.try_get("name").map_err(db)?,
        location_type: location_type
            .parse::<LocationType>()
            .map_err(AppError::internal)?,
        active: row.try_get("active").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
        created_at: row.try_get::<OffsetDateTime, _>("created_at").map_err(db)?,
    })
}

pub(crate) fn organization_row(row: &PgRow) -> AppResult<Organization> {
    Ok(Organization {
        id: OrganizationId::from_uuid(row.try_get("id").map_err(db)?),
        code: row.try_get("code").map_err(db)?,
        name: row.try_get("name").map_err(db)?,
        active: row.try_get("active").map_err(db)?,
    })
}

async fn require_timezone(conn: &mut PgConnection, tz: &str) -> AppResult<()> {
    let known: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1)")
            .bind(tz)
            .fetch_one(conn)
            .await
            .map_err(db)?;
    if known {
        Ok(())
    } else {
        Err(AppError::field(
            "timezone",
            format!("unknown time zone '{tz}'"),
        ))
    }
}

fn branch_audit(b: &Branch) -> serde_json::Value {
    json!({"code": b.code, "name": b.name, "kind": b.kind, "timezone": b.timezone, "active": b.active})
}

impl OrganizationStore for PgDirectory {
    async fn create_organization(
        &self,
        code: &Code,
        name: &str,
        actor: &Actor,
    ) -> AppResult<Organization> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let row = sqlx::query(
            "INSERT INTO organizations (id, code, name) VALUES ($1, $2, $3)
             RETURNING id, code, name, active",
        )
        .bind(OrganizationId::new().as_uuid())
        .bind(code.as_str())
        .bind(name)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
                code: "DUPLICATE_CODE",
                message: format!("organization {} already exists", code.as_str()),
            },
            _ => db(e),
        })?;
        let org = organization_row(&row)?;
        audit(
            &mut tx,
            org.id,
            actor,
            None,
            AuditEntry {
                action: "organization.created",
                object_type: "organization",
                object_id: Some(org.id.as_uuid()),
                reason: None,
                changes: json!({"after": {"code": org.code, "name": org.name}}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(org)
    }

    async fn find_organization(&self, code: &str) -> AppResult<Option<Organization>> {
        let row = sqlx::query("SELECT id, code, name, active FROM organizations WHERE code = $1")
            .bind(code.trim().to_ascii_uppercase())
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?;
        row.as_ref().map(organization_row).transpose()
    }

    async fn list_branches(&self, org: OrganizationId) -> AppResult<Vec<Branch>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            branch_columns!(),
            " FROM branches WHERE organization_id = $1
             ORDER BY (kind = 'main_warehouse') DESC, code LIMIT 1000"
        ))
        .bind(org.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(branch_row).collect()
    }

    async fn get_branch(&self, org: OrganizationId, id: BranchId) -> AppResult<Option<Branch>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            branch_columns!(),
            " FROM branches WHERE organization_id = $1 AND id = $2"
        ))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.as_ref().map(branch_row).transpose()
    }

    async fn create_branch(&self, meta: &CommandMeta, new: &NewBranch) -> AppResult<Branch> {
        const SCOPE: &str = "branches.create";
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(branch) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(branch);
        }
        require_timezone(&mut tx, &new.timezone).await?;
        let row = sqlx::query(concat!(
            "INSERT INTO branches (id, organization_id, code, name, kind, timezone)
             VALUES ($1, $2, $3, $4, $5::branch_kind, $6)
             RETURNING ",
            branch_columns!()
        ))
        .bind(BranchId::new().as_uuid())
        .bind(meta.organization_id.as_uuid())
        .bind(new.code.as_str())
        .bind(&new.name)
        .bind(new.kind.as_str())
        .bind(&new.timezone)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, name)) if c == UNIQUE_VIOLATION && name == "branches_one_main_warehouse" => {
                AppError::Duplicate {
                    code: "MAIN_WAREHOUSE_EXISTS",
                    message: "the organization already has a main warehouse".into(),
                }
            }
            Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
                code: "DUPLICATE_CODE",
                message: format!("branch code {} is already used", new.code.as_str()),
            },
            _ => db(e),
        })?;
        let branch = branch_row(&row)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "organization.branch.created",
                object_type: "branch",
                object_id: Some(branch.id.as_uuid()),
                reason: None,
                changes: json!({"after": branch_audit(&branch)}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &branch).await?;
        tx.commit().await.map_err(db)?;
        Ok(branch)
    }

    async fn update_branch(
        &self,
        meta: &CommandMeta,
        id: BranchId,
        expected_version: i32,
        changes: &BranchChanges,
    ) -> AppResult<Branch> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let row = sqlx::query(concat!(
            "SELECT ",
            branch_columns!(),
            " FROM branches WHERE organization_id = $1 AND id = $2 FOR UPDATE"
        ))
        .bind(meta.organization_id.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("branch"))?;
        let before = branch_row(&row)?;
        check_version(before.version, expected_version)?;
        if let Some(tz) = &changes.timezone {
            require_timezone(&mut tx, tz).await?;
        }
        let row = sqlx::query(concat!(
            "UPDATE branches SET
                name = COALESCE($3, name),
                timezone = COALESCE($4, timezone),
                active = COALESCE($5, active),
                version = version + 1,
                updated_at = now()
             WHERE organization_id = $1 AND id = $2
             RETURNING ",
            branch_columns!()
        ))
        .bind(meta.organization_id.as_uuid())
        .bind(id.as_uuid())
        .bind(changes.name.as_deref())
        .bind(changes.timezone.as_deref())
        .bind(changes.active)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let after = branch_row(&row)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "organization.branch.updated",
                object_type: "branch",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"before": branch_audit(&before), "after": branch_audit(&after)}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn list_locations(
        &self,
        org: OrganizationId,
        branch: BranchId,
    ) -> AppResult<Vec<Location>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            location_columns!(),
            " FROM locations
             WHERE organization_id = $1 AND branch_id = $2 ORDER BY code LIMIT 5000"
        ))
        .bind(org.as_uuid())
        .bind(branch.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(location_row).collect()
    }

    async fn create_location(&self, meta: &CommandMeta, new: &NewLocation) -> AppResult<Location> {
        const SCOPE: &str = "locations.create";
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(location) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(location);
        }
        let row = sqlx::query(concat!("INSERT INTO locations (id, organization_id, branch_id, parent_location_id, code, name, location_type)
             VALUES ($1, $2, $3, $4, $5, $6, $7::location_type)
             RETURNING ", location_columns!()))
        .bind(LocationId::new().as_uuid())
        .bind(meta.organization_id.as_uuid())
        .bind(new.branch_id.as_uuid())
        .bind(new.parent_location_id.map(|p| p.as_uuid()))
        .bind(new.code.as_str())
        .bind(&new.name)
        .bind(new.location_type.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
                code: "DUPLICATE_CODE",
                message: format!("location code {} is already used", new.code.as_str()),
            },
            // Composite keys: the branch or parent is in another organization or branch.
            Some((c, name)) if c == FOREIGN_KEY_VIOLATION && name.contains("parent") => {
                AppError::field("parent_location_id", "must be a location in the same branch")
            }
            Some((c, _)) if c == FOREIGN_KEY_VIOLATION => AppError::NotFound("branch"),
            _ => db(e),
        })?;
        let location = location_row(&row)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "organization.location.created",
                object_type: "location",
                object_id: Some(location.id.as_uuid()),
                reason: None,
                changes: json!({"after": {
                    "branch_id": location.branch_id,
                    "parent_location_id": location.parent_location_id,
                    "code": location.code,
                    "name": location.name,
                    "location_type": location.location_type,
                }}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &location).await?;
        tx.commit().await.map_err(db)?;
        Ok(location)
    }
}
