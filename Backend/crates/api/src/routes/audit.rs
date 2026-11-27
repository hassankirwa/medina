//! Audit evidence.

use axum::Json;
use axum::extract::State;
use medina_application::audit;
use medina_application::context::Page;
use medina_application::ports::store::AuditFilter;
use medina_domain::shared::ids::UserId;
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::AuditEventPage;
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiQuery, Auth};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AuditQuery {
    /// e.g. `user`, `branch`, `location`, `membership`.
    pub object_type: Option<String>,
    pub object_id: Option<Uuid>,
    pub actor_user_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// Audit events for the caller's organization, newest first. Requires `audit.read`.
#[utoipa::path(get, path = "/api/v1/audit-events", operation_id = "list_audit_events", tag = "audit", security(("bearer" = [])),
    params(AuditQuery),
    responses((status = 200, body = AuditEventPage), (status = 403, body = ErrorBody)))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<AuditQuery>,
) -> Result<Json<AuditEventPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = AuditFilter {
        object_type: q.object_type,
        object_id: q.object_id,
        actor_user_id: q.actor_user_id.map(UserId::from_uuid),
    };
    let result = audit::list_events(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(AuditEventPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}
