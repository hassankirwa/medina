//! My Tasks route (plan `sales-customers`, phase 4; design X1).

use axum::Json;
use axum::extract::State;
use medina_application::tasks::{self, TaskFilter};
use medina_domain::shared::ids::BranchId;

use crate::bootstrap::AppState;
use crate::dto::tasks::{TaskPageDto, TaskQuery};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiQuery, Auth};

/// What waits for the caller's decision across modules (price changes and agreements, credit
/// limits, transfers, purchase orders, catalogue reviews, quality release), or what they
/// decided in the last 90 days. Lists only documents the caller may decide where they are
/// decided; their own are listed with `self_created: true`. Empty for a caller who decides
/// nothing.
#[utoipa::path(get, path = "/api/v1/my-tasks", operation_id = "list_my_tasks", tag = "tasks", security(("bearer" = [])),
    params(TaskQuery),
    responses(
        (status = 200, body = TaskPageDto),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<TaskQuery>,
) -> Result<Json<TaskPageDto>, ApiError> {
    let filter = TaskFilter {
        view: q.view.unwrap_or_default().into(),
        task_type: q.task_type.map(Into::into),
        branch: q.branch_id.map(BranchId::from_uuid),
        after: q.after,
        limit: q.limit,
    };
    let page = tasks::my_tasks(&state.directory, &p, &filter)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(TaskPageDto {
        items: page.items.into_iter().map(Into::into).collect(),
        next_cursor: page.next_cursor,
        total: page.total,
    }))
}
