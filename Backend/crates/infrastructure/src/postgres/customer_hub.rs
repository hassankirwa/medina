//! Customer hub store (plan `customer-hub`, H1): documents kept with a customer. Each upload
//! and removal is one transaction with its audit event on the customer.

use medina_application::context::CommandMeta;
use medina_application::ports::customer_hub::{
    CustomerDocument, CustomerDocumentStore, NewDocument,
};
use medina_application::{AppError, AppResult};
use medina_domain::shared::ids::{CustomerDocumentId, CustomerId, OrganizationId, UserId};
use serde_json::json;
use sqlx::Row;
use sqlx::postgres::PgRow;

use super::PgDirectory;
use super::support::{AuditEntry, UNIQUE_VIOLATION, audit_meta, constraint, db};

const DOCUMENT_SELECT: &str = "SELECT d.id, d.customer_id, d.kind::text AS kind, d.file_name,
        d.content_type, d.size_bytes, d.sha256, d.note, d.uploaded_by,
        u.display_name AS uploaded_by_name, d.uploaded_at
     FROM customer_documents d
     LEFT JOIN users u ON u.id = d.uploaded_by";

/// The same, with the bytes.
const CONTENT_SELECT: &str = "SELECT d.id, d.customer_id, d.kind::text AS kind, d.file_name,
        d.content_type, d.size_bytes, d.sha256, d.note, d.uploaded_by,
        u.display_name AS uploaded_by_name, d.uploaded_at, d.content
     FROM customer_documents d
     LEFT JOIN users u ON u.id = d.uploaded_by";

fn document_row(r: &PgRow) -> AppResult<CustomerDocument> {
    let kind: String = r.try_get("kind").map_err(db)?;
    Ok(CustomerDocument {
        id: CustomerDocumentId::from_uuid(r.try_get("id").map_err(db)?),
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        kind: kind.parse().map_err(AppError::internal)?,
        file_name: r.try_get("file_name").map_err(db)?,
        content_type: r.try_get("content_type").map_err(db)?,
        size_bytes: r.try_get("size_bytes").map_err(db)?,
        sha256: r.try_get("sha256").map_err(db)?,
        note: r.try_get("note").map_err(db)?,
        uploaded_by: UserId::from_uuid(r.try_get("uploaded_by").map_err(db)?),
        uploaded_by_name: r.try_get("uploaded_by_name").map_err(db)?,
        uploaded_at: r.try_get("uploaded_at").map_err(db)?,
    })
}

fn audit_of(d: &CustomerDocument) -> serde_json::Value {
    json!({
        "document_id": d.id, "kind": d.kind, "file_name": d.file_name,
        "content_type": d.content_type, "size_bytes": d.size_bytes, "sha256": d.sha256,
        "note": d.note, "uploaded_by": d.uploaded_by,
    })
}

impl CustomerDocumentStore for PgDirectory {
    async fn add_document(
        &self,
        meta: &CommandMeta,
        customer: CustomerId,
        document: &NewDocument,
    ) -> AppResult<CustomerDocument> {
        let user = meta
            .actor
            .user_id()
            .ok_or_else(|| AppError::Forbidden("documents are kept by signed-in staff".into()))?;
        let org = meta.organization_id;
        let id = CustomerDocumentId::new();
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query(
            "INSERT INTO customer_documents (id, organization_id, customer_id, kind, file_name,
                 content_type, size_bytes, sha256, note, content, uploaded_by)
             VALUES ($1, $2, $3, $4::customer_document_kind, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(customer.as_uuid())
        .bind(document.kind.as_str())
        .bind(&document.file_name)
        .bind(document.content_type)
        .bind(i32::try_from(document.content.len()).map_err(AppError::internal)?)
        .bind(&document.sha256)
        .bind(&document.note)
        .bind(&document.content)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((code, name))
                if code == UNIQUE_VIOLATION && name == "customer_documents_same_file" =>
            {
                AppError::Duplicate {
                    code: "DUPLICATE_DOCUMENT",
                    message: "this customer already has this file".into(),
                }
            }
            _ => db(e),
        })?;
        let stored = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{DOCUMENT_SELECT} WHERE d.organization_id = $1 AND d.id = $2"
        )))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)
        .and_then(|r| document_row(&r))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "customer.document_added",
                object_type: "customer",
                object_id: Some(customer.as_uuid()),
                reason: None,
                changes: json!({ "after": audit_of(&stored) }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(stored)
    }

    async fn list_documents(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> AppResult<Vec<CustomerDocument>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{DOCUMENT_SELECT} WHERE d.organization_id = $1 AND d.customer_id = $2
             ORDER BY d.uploaded_at DESC, d.id DESC"
        )))
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        .map(document_row)
        .collect()
    }

    async fn count_documents(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> AppResult<i64> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        sqlx::query_scalar(
            "SELECT count(*) FROM customer_documents
             WHERE organization_id = $1 AND customer_id = $2",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)
    }

    async fn get_document(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        id: CustomerDocumentId,
    ) -> AppResult<Option<CustomerDocument>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{DOCUMENT_SELECT}
             WHERE d.organization_id = $1 AND d.customer_id = $2 AND d.id = $3"
        )))
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(document_row)
        .transpose()
    }

    async fn document_content(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        id: CustomerDocumentId,
    ) -> AppResult<Option<(CustomerDocument, Vec<u8>)>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{CONTENT_SELECT}
             WHERE d.organization_id = $1 AND d.customer_id = $2 AND d.id = $3"
        )))
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        else {
            return Ok(None);
        };
        let content: Vec<u8> = row.try_get("content").map_err(db)?;
        Ok(Some((document_row(&row)?, content)))
    }

    async fn remove_document(
        &self,
        meta: &CommandMeta,
        customer: CustomerId,
        id: CustomerDocumentId,
    ) -> AppResult<()> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{DOCUMENT_SELECT}
             WHERE d.organization_id = $1 AND d.customer_id = $2 AND d.id = $3
             FOR UPDATE OF d"
        )))
        .bind(org.as_uuid())
        .bind(customer.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        else {
            return Err(AppError::NotFound("document"));
        };
        let before = document_row(&row)?;
        sqlx::query("DELETE FROM customer_documents WHERE organization_id = $1 AND id = $2")
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "customer.document_removed",
                object_type: "customer",
                object_id: Some(customer.as_uuid()),
                reason: None,
                changes: json!({ "before": audit_of(&before) }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(())
    }
}
