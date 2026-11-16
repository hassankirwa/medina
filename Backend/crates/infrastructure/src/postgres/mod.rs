//! PostgreSQL pool, migrations and adapters.

pub mod jobs;
pub mod readiness;

use sqlx::migrate::Migrator;
pub use sqlx::postgres::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::config::DatabaseConfig;

/// Migrations embedded at compile time. Applied by `medina migrate run`, never at API startup.
pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// Lazily connecting pool: the API can start and report not-ready while the database is down.
pub fn connect_lazy(config: &DatabaseConfig) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(config.max_connections)
        .acquire_timeout(config.acquire_timeout)
        .connect_lazy(&config.url)
}

pub async fn connect(config: &DatabaseConfig) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(config.max_connections)
        .acquire_timeout(config.acquire_timeout)
        .connect(&config.url)
        .await
}

/// Versions of successfully applied migrations; errors if the migration table does not exist.
pub async fn applied_migration_versions(pool: &PgPool) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
        .fetch_all(pool)
        .await
}
