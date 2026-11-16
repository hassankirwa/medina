//! Audit event queries. Events are written by `support::audit` inside command transactions.

use medina_application::AppResult;
use medina_application::context::{Page, Paged};
use medina_application::ports::store::{AuditEvent, AuditFilter, AuditStore};
use medina_domain::shared::ids::{OrganizationId, UserId};
use sqlx::Row;

use super::PgDirectory;
use super::support::db;

impl AuditStore for PgDirectory {
    async fn list_audit_events(
        &self,
        org: OrganizationId,
        filter: &AuditFilter,
        page: Page,
    ) -> AppResult<Paged<AuditEvent>> {
        let rows = sqlx::query(
            "SELECT id, actor_type::text AS actor_type, actor_user_id, actor_label, session_id, action,
                    object_type, object_id, reason, changes, request_id, occurred_at
             FROM audit_events
             WHERE organization_id = $1
               AND ($2::text IS NULL OR object_type = $2)
               AND ($3::uuid IS NULL OR object_id = $3)
               AND ($4::uuid IS NULL OR actor_user_id = $4)
               AND ($5::uuid IS NULL OR id < $5)
             ORDER BY id DESC LIMIT $6",
        )
        .bind(org.as_uuid())
        .bind(filter.object_type.as_deref())
        .bind(filter.object_id)
        .bind(filter.actor_user_id.map(|u| u.as_uuid()))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|r| {
                let actor: Option<uuid::Uuid> = r.try_get("actor_user_id").map_err(db)?;
                Ok(AuditEvent {
                    id: r.try_get("id").map_err(db)?,
                    actor_type: r.try_get("actor_type").map_err(db)?,
                    actor_user_id: actor.map(UserId::from_uuid),
                    actor_label: r.try_get("actor_label").map_err(db)?,
                    session_id: r.try_get("session_id").map_err(db)?,
                    action: r.try_get("action").map_err(db)?,
                    object_type: r.try_get("object_type").map_err(db)?,
                    object_id: r.try_get("object_id").map_err(db)?,
                    reason: r.try_get("reason").map_err(db)?,
                    changes: r.try_get("changes").map_err(db)?,
                    request_id: r.try_get("request_id").map_err(db)?,
                    occurred_at: r.try_get("occurred_at").map_err(db)?,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        let next_cursor = if more {
            items.last().map(|e| e.id)
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }
}
