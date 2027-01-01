use anyhow::Context;
use medina_api::{AppState, router};
use medina_infrastructure::config::{
    ApiConfig, AppEnv, AuthConfig, DatabaseConfig, LogConfig, MailConfig, login_emails_enabled,
};
use medina_infrastructure::oidc::JwtVerifier;
use medina_infrastructure::postgres::{self, PgDirectory, readiness::PgReadiness};
use medina_infrastructure::{observability, shutdown};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    observability::init_tracing(LogConfig::from_env()?);
    let db = DatabaseConfig::from_env()?;
    let api = ApiConfig::from_env()?;
    let env = AppEnv::from_env()?;
    let auth = AuthConfig::from_env(env)?;
    let mail = MailConfig::from_env(env)?;

    // Lazy pool: the API starts even if the database is down and reports not-ready.
    let pool = postgres::connect_lazy(&db).context("invalid database configuration")?;
    // Signing keys load lazily; until they do, readiness reports not-ready and requests get 401.
    let verifier = JwtVerifier::remote(&auth).context("cannot build identity provider client")?;
    tracing::info!(issuer = %auth.issuer, audience = %auth.audience, ?env, "OIDC resource server");
    let mailer =
        medina_infrastructure::mail::mailer(&mail).context("invalid mail configuration")?;
    match &mail.smtp {
        Some(s) => {
            tracing::info!(host = %s.host, port = s.port, tls = ?s.tls, from = %s.from, "email via SMTP")
        }
        None => tracing::info!("email disabled: SMTP_HOST is not set"),
    }
    let login_emails = login_emails_enabled();
    tracing::info!(login_emails, "invitation and password-reset emails");
    let app = router(
        AppState {
            readiness: PgReadiness::new(pool.clone()),
            verifier,
            directory: PgDirectory::new(pool.clone()).with_login_emails(login_emails),
            mailer,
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
