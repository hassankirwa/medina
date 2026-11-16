use anyhow::Context;
use medina_api::{AppState, router};
use medina_infrastructure::config::{ApiConfig, DatabaseConfig, LogConfig};
use medina_infrastructure::postgres::{self, readiness::PgReadiness};
use medina_infrastructure::{observability, shutdown};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    observability::init_tracing(LogConfig::from_env()?);
    let db = DatabaseConfig::from_env()?;
    let api = ApiConfig::from_env()?;

    // Lazy pool: the API starts even if the database is down and reports not-ready.
    let pool = postgres::connect_lazy(&db).context("invalid database configuration")?;
    let app = router(
        AppState {
            readiness: PgReadiness::new(pool.clone()),
        },
        api.request_timeout,
    );

    let listener = tokio::net::TcpListener::bind(api.bind_addr)
        .await
        .with_context(|| format!("cannot bind {}", api.bind_addr))?;
    tracing::info!(addr = %api.bind_addr, "medina-api listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown::signal())
        .await?;
    pool.close().await;
    tracing::info!("medina-api stopped");
    Ok(())
}
