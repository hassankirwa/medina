//! Invitation and password-reset emails: one row per email asked for, its job in the same
//! transaction, and how it ended. The call to Keycloak happens between transactions.

use medina_application::context::{Actor, CommandMeta};
use medina_application::login_emails::{LOGIN_EMAIL_JOB, LoginEmailPayload};
use medina_application::ports::login_emails::{
    LoginEmailPurpose, LoginEmailRecipient, LoginEmailStore,
};
use medina_application::ports::store::Member;
use medina_application::{AppError, AppResult};
use medina_domain::shared::ids::{LoginEmailId, OrganizationId, UserId};
use serde_json::json;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::identity::load_member;
use super::jobs::{NewJob, PgJobQueue};
use super::support::{AuditEntry, Claim, audit, audit_meta, claim, complete, db};

const SCOPE: &str = "users.login_email";
const MAX_ERROR: usize = 500;

/// Records an email and queues its job, in the caller's transaction.
pub(super) async fn queue_login_email(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    purpose: LoginEmailPurpose,
) -> AppResult<()> {
    let id = LoginEmailId::new();
    sqlx::query(
        "INSERT INTO login_emails (id, organization_id, user_id, purpose, requested_by)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(user.as_uuid())
    .bind(purpose.as_str())
    .bind(meta.actor.user_id().map(|u| u.as_uuid()))
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "identity.login_email.requested",
            object_type: "user",
            object_id: Some(user.as_uuid()),
            reason: None,
            changes: json!({"login_email_id": id.as_uuid(), "purpose": purpose}),
        },
    )
    .await?;
    let payload = serde_json::to_value(LoginEmailPayload {
        login_email_id: id.as_uuid(),
    })
    .map_err(AppError::internal)?;
    PgJobQueue::enqueue(&mut *conn, &NewJob::new(LOGIN_EMAIL_JOB, payload))
        .await
        .map_err(db)?;
    Ok(())
}

impl LoginEmailStore for PgDirectory {
    fn login_emails_enabled(&self) -> bool {
        self.login_emails
    }

    async fn request_login_email(&self, meta: &CommandMeta, user: UserId) -> AppResult<Member> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(member) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(member);
        }
        // The lock keeps two requests for one person apart.
        let row = sqlx::query(
            "SELECT m.status::text AS membership, u.status::text AS login
             FROM memberships m JOIN users u ON u.id = m.user_id
             WHERE m.organization_id = $1 AND m.user_id = $2 FOR UPDATE OF m",
        )
        .bind(org.as_uuid())
        .bind(user.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("user"))?;
        let membership: String = row.try_get("membership").map_err(db)?;
        let login: String = row.try_get("login").map_err(db)?;
        if membership != "active" {
            return Err(AppError::InvalidState(
                "their access is suspended; reactivate it first".into(),
            ));
        }
        let purpose = match login.as_str() {
            "invited" => LoginEmailPurpose::Invitation,
            "active" => LoginEmailPurpose::PasswordReset,
            _ => return Err(AppError::InvalidState("their account is disabled".into())),
        };
        // Retries end within two minutes: one still pending after ten lost its worker.
        sqlx::query(
            "UPDATE login_emails SET status = 'failed', finished_at = now(),
                    error = 'it was never sent; a new one was asked for'
             WHERE organization_id = $1 AND user_id = $2 AND status = 'pending'
               AND requested_at < now() - interval '10 minutes'",
        )
        .bind(org.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM login_emails
                            WHERE organization_id = $1 AND user_id = $2 AND status = 'pending')",
        )
        .bind(org.as_uuid())
        .bind(user.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if waiting {
            return Err(AppError::InvalidState(
                "an email to this person is already on its way".into(),
            ));
        }
        queue_login_email(&mut tx, meta, user, purpose).await?;
        let member = load_member(&mut tx, org, user)
            .await?
            .ok_or_else(|| AppError::internal("member vanished"))?;
        complete(&mut tx, meta, SCOPE, &member).await?;
        tx.commit().await.map_err(db)?;
        Ok(member)
    }

    async fn pending_login_email(
        &self,
        id: LoginEmailId,
    ) -> AppResult<Option<LoginEmailRecipient>> {
        let row = sqlx::query(
            "SELECT u.email, u.display_name, u.idp_subject, e.purpose,
                    m.status = 'active' AND u.status <> 'disabled' AS has_access
             FROM login_emails e
             JOIN users u ON u.id = e.user_id
             JOIN memberships m ON m.organization_id = e.organization_id AND m.user_id = e.user_id
             WHERE e.id = $1 AND e.status = 'pending'",
        )
        .bind(id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.map(|r| {
            let purpose: String = r.try_get("purpose").map_err(db)?;
            Ok(LoginEmailRecipient {
                email: r.try_get("email").map_err(db)?,
                display_name: r.try_get("display_name").map_err(db)?,
                subject: r.try_get("idp_subject").map_err(db)?,
                purpose: purpose.parse().map_err(AppError::internal)?,
                has_access: r.try_get("has_access").map_err(db)?,
            })
        })
        .transpose()
    }

    async fn finish_login_email(
        &self,
        id: LoginEmailId,
        outcome: Result<(), &str>,
    ) -> AppResult<()> {
        let error: Option<String> = outcome.err().map(|e| e.chars().take(MAX_ERROR).collect());
        let (status, action) = match error {
            None => ("sent", "identity.login_email.sent"),
            Some(_) => ("failed", "identity.login_email.failed"),
        };
        let mut tx = self.pool.begin().await.map_err(db)?;
        let ended = sqlx::query(
            "UPDATE login_emails SET status = $2, error = $3, finished_at = now()
             WHERE id = $1 AND status = 'pending'
             RETURNING organization_id, user_id, purpose",
        )
        .bind(id.as_uuid())
        .bind(status)
        .bind(&error)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let Some(row) = ended else {
            return Ok(());
        };
        let org: Uuid = row.try_get("organization_id").map_err(db)?;
        let user: Uuid = row.try_get("user_id").map_err(db)?;
        let purpose: String = row.try_get("purpose").map_err(db)?;
        audit(
            &mut tx,
            OrganizationId::from_uuid(org),
            &Actor::Service {
                label: "medina-worker".into(),
            },
            None,
            AuditEntry {
                action,
                object_type: "user",
                object_id: Some(user),
                reason: None,
                changes: json!({"login_email_id": id.as_uuid(), "purpose": purpose, "error": error}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)
    }
}
