//! OpenAPI document generated from the implemented handlers and DTOs.

use axum::Json;
use utoipa::OpenApi;

use crate::errors::ErrorBody;
use crate::routes::health;

#[derive(OpenApi)]
#[openapi(
    info(title = "Medina Remedies API", description = "Medina operational backend."),
    paths(health::live, health::ready),
    components(schemas(ErrorBody)),
    tags((name = "health", description = "Liveness and readiness"))
)]
pub struct ApiDoc;

pub fn document() -> utoipa::openapi::OpenApi {
    ApiDoc::openapi()
}

pub async fn serve() -> Json<utoipa::openapi::OpenApi> {
    Json(document())
}
