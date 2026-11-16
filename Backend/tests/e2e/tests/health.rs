use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use medina_e2e::{app, get, json, send};
use medina_infrastructure::config::DatabaseConfig;
use medina_infrastructure::postgres;
use sqlx::PgPool;

#[sqlx::test(migrations = "../../migrations")]
async fn live_is_ok_and_assigns_request_id(pool: PgPool) {
    let res = get(app(pool), "/health/live").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().contains_key("x-request-id"));
    assert_eq!(json(res).await["status"], "ok");
}

#[sqlx::test(migrations = "../../migrations")]
async fn ready_when_database_reachable_and_migrated(pool: PgPool) {
    let res = get(app(pool), "/health/ready").await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json(res).await;
    assert_eq!(body["status"], "ready");
    assert_eq!(body["checks"][0]["name"], "database");
    assert_eq!(body["checks"][1]["name"], "schema");
    assert_eq!(body["checks"][1]["detail"], "up to date");
}

#[sqlx::test(migrations = false)]
async fn not_ready_when_migrations_missing(pool: PgPool) {
    let res = get(app(pool), "/health/ready").await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(res).await;
    assert_eq!(body["status"], "not_ready");
    assert_eq!(body["checks"][1]["ok"], false);
}

#[sqlx::test(migrations = false)]
async fn not_ready_when_a_migration_is_pending(pool: PgPool) {
    // Apply everything, then forget the newest migration to simulate a deploy ahead of its schema.
    postgres::MIGRATOR.run(&pool).await.expect("migrate");
    sqlx::query(
        "DELETE FROM _sqlx_migrations WHERE version = (SELECT max(version) FROM _sqlx_migrations)",
    )
    .execute(&pool)
    .await
    .expect("delete");
    let res = get(app(pool), "/health/ready").await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        json(res).await["checks"][1]["detail"],
        "1 pending migration(s)"
    );
}

#[tokio::test]
async fn not_ready_when_database_unreachable() {
    let cfg = DatabaseConfig {
        url: "postgres://nobody:secret@127.0.0.1:1/none".into(),
        max_connections: 1,
        acquire_timeout: Duration::from_millis(500),
    };
    let pool = postgres::connect_lazy(&cfg).expect("lazy pool");
    let res = get(app(pool), "/health/ready").await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(res).await;
    assert_eq!(body["checks"][0]["detail"], "unreachable");
    assert!(
        !body.to_string().contains("secret"),
        "credentials must not leak"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn unknown_route_returns_error_envelope_with_request_id(pool: PgPool) {
    let req = Request::get("/api/v1/nope")
        .header("x-request-id", "test-req-123")
        .body(Body::empty())
        .expect("request");
    let res = send(app(pool), req).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(res.headers()["x-request-id"], "test-req-123");
    let body = json(res).await;
    assert_eq!(body["code"], "NOT_FOUND");
    assert_eq!(body["request_id"], "test-req-123");
    assert!(body["details"].is_object());
}

#[sqlx::test(migrations = "../../migrations")]
async fn openapi_document_lists_implemented_routes(pool: PgPool) {
    let res = get(app(pool), "/api-docs/openapi.json").await;
    assert_eq!(res.status(), StatusCode::OK);
    let body = json(res).await;
    assert!(body["paths"]["/health/live"].is_object());
    assert!(body["paths"]["/health/ready"].is_object());
}
