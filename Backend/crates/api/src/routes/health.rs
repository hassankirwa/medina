use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::bootstrap::AppState;

#[derive(Debug, Serialize, ToSchema)]
pub struct LiveResponse {
    /// Always `ok` when the process can answer.
    pub status: &'static str,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DependencyCheckDto {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReadyResponse {
    /// `ready` or `not_ready`.
    pub status: &'static str,
    pub checks: Vec<DependencyCheckDto>,
}

/// Process is running. Does not touch dependencies.
#[utoipa::path(get, path = "/health/live", tag = "health",
    responses((status = 200, body = LiveResponse)))]
pub async fn live() -> Json<LiveResponse> {
    Json(LiveResponse { status: "ok" })
}

/// Database reachable, all migrations applied, and identity-provider signing keys loaded.
#[utoipa::path(get, path = "/health/ready", tag = "health",
    responses(
        (status = 200, body = ReadyResponse, description = "Ready to serve traffic"),
        (status = 503, body = ReadyResponse, description = "A required dependency is unavailable"),
    ))]
pub async fn ready(State(state): State<AppState>) -> (StatusCode, Json<ReadyResponse>) {
    let mut report = medina_application::health::readiness(&state.readiness).await;
    let identity = state.verifier.check().await;
    report.ready &= identity.ok;
    report.checks.push(identity);
    let status = if report.ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let body = ReadyResponse {
        status: if report.ready { "ready" } else { "not_ready" },
        checks: report
            .checks
            .into_iter()
            .map(|c| DependencyCheckDto {
                name: c.name,
                ok: c.ok,
                detail: c.detail,
            })
            .collect(),
    };
    (status, Json(body))
}
