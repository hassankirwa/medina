//! Emails sent with a purchase order attached (plan purchase-order-documents C.1): one row per
//! attempt, with its audit event, in one transaction. The email itself went out before this
//! transaction began: no network call holds a database transaction open.

use medina_application::context::CommandMeta;
use medina_application::ports::purchase_order_emails::{
    EmailStatus, NewOrderEmail, PurchaseOrderEmail, PurchaseOrderEmailStore,
};
use medina_application::{AppError, AppResult};
use medina_domain::shared::ids::{OrganizationId, PurchaseOrderEmailId, PurchaseOrderId, UserId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, Row};

use super::PgDirectory;
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, db, peek};

const SCOPE: &str = "procurement.purchase_order.email";
const COLUMNS: &str = "id, purchase_order_id, to_addresses, cc_addresses, subject, body, \
     attachment_filename, attachment_bytes, status, error, message_id, sent_by, sent_at";

fn email_row(row: &PgRow) -> AppResult<PurchaseOrderEmail> {
    let status: String = row.try_get("status").map_err(db)?;
    Ok(PurchaseOrderEmail {
        id: PurchaseOrderEmailId::from_uuid(row.try_get("id").map_err(db)?),
        purchase_order_id: PurchaseOrderId::from_uuid(
            row.try_get("purchase_order_id").map_err(db)?,
        ),
        to: row.try_get("to_addresses").map_err(db)?,
        cc: row.try_get("cc_addresses").map_err(db)?,
        subject: row.try_get("subject").map_err(db)?,
        body: row.try_get("body").map_err(db)?,
        attachment_filename: row.try_get("attachment_filename").map_err(db)?,
        attachment_bytes: row.try_get("attachment_bytes").map_err(db)?,
        status: status.parse().map_err(AppError::internal)?,
        error: row.try_get("error").map_err(db)?,
        message_id: row.try_get("message_id").map_err(db)?,
        sent_by: UserId::from_uuid(row.try_get("sent_by").map_err(db)?),
        sent_at: row.try_get("sent_at").map_err(db)?,
    })
}

impl PurchaseOrderEmailStore for PgDirectory {
    async fn replayed_email(&self, meta: &CommandMeta) -> AppResult<Option<PurchaseOrderEmail>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        peek(&mut conn, meta, SCOPE).await
    }

    async fn record_email(
        &self,
        meta: &CommandMeta,
        email: &NewOrderEmail,
    ) -> AppResult<PurchaseOrderEmail> {
        let user = meta
            .actor
            .user_id()
            .ok_or_else(|| AppError::Forbidden("orders are emailed by signed-in staff".into()))?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        // A request racing this one with the same key sent too; keep the first record.
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let id = PurchaseOrderEmailId::new();
        let row = sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO purchase_order_emails
                (id, organization_id, purchase_order_id, to_addresses, cc_addresses, subject,
                 body, attachment_filename, attachment_bytes, status, error, message_id, sent_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             RETURNING {COLUMNS}"
        )))
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(email.purchase_order_id.as_uuid())
        .bind(&email.to)
        .bind(&email.cc)
        .bind(&email.subject)
        .bind(&email.body)
        .bind(&email.attachment_filename)
        .bind(email.attachment_bytes)
        .bind(email.status.as_str())
        .bind(email.error.as_deref())
        .bind(email.message_id.as_deref())
        .bind(user.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let recorded = email_row(&row)?;
        let action = match email.status {
            EmailStatus::Sent => "procurement.purchase_order.emailed",
            EmailStatus::Failed => "procurement.purchase_order.email_failed",
        };
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action,
                object_type: "purchase_order",
                object_id: Some(email.purchase_order_id.as_uuid()),
                reason: None,
                changes: json!({
                    "email_id": id.as_uuid(), "number": email.number, "to": email.to,
                    "cc": email.cc, "subject": email.subject,
                    "attachment": email.attachment_filename,
                    "attachment_bytes": email.attachment_bytes,
                    "status": email.status, "error": email.error,
                    "message_id": email.message_id,
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &recorded).await?;
        tx.commit().await.map_err(db)?;
        Ok(recorded)
    }

    async fn list_emails(
        &self,
        organization: OrganizationId,
        order: PurchaseOrderId,
    ) -> AppResult<Vec<PurchaseOrderEmail>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM purchase_order_emails
             WHERE organization_id = $1 AND purchase_order_id = $2
             ORDER BY sent_at DESC, id DESC"
        )))
        .bind(organization.as_uuid())
        .bind(order.as_uuid())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        rows.iter().map(email_row).collect()
    }
}
