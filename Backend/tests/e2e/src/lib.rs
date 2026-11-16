//! Shared helpers for database-backed end-to-end tests.
//!
//! Tests use `#[sqlx::test]`, which creates an isolated database per test from
//! `DATABASE_URL`. Tests fail (they are never skipped) when it is not set.

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, Response};
use http_body_util::BodyExt;
use medina_api::{AppState, router};
use medina_infrastructure::postgres::readiness::PgReadiness;
use sqlx::PgPool;
use tower::ServiceExt;

pub fn app(pool: PgPool) -> Router {
    router(
        AppState {
            readiness: PgReadiness::new(pool),
        },
        Duration::from_secs(10),
    )
}

pub async fn get(app: Router, path: &str) -> Response<Body> {
    send(
        app,
        Request::get(path).body(Body::empty()).expect("request"),
    )
    .await
}

pub async fn send(app: Router, request: Request<Body>) -> Response<Body> {
    app.oneshot(request).await.expect("infallible router")
}

pub async fn json(response: Response<Body>) -> serde_json::Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("JSON body")
}
