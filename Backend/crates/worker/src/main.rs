//! Background worker: runs durable jobs with leases until a shutdown signal.
//! A job in progress is finished (or its lease left to expire) before exit.

use std::time::Duration;

use anyhow::Context;
use medina_application::credit_rules::{self, CreditRulesHandler};
use medina_application::imports::ImportStepHandler;
use medina_application::jobs::{JobRunner, RunnerConfig, TickOutcome};
use medina_application::login_emails::LoginEmailHandler;
use medina_application::reservations::ReservationExpiryHandler;
use medina_infrastructure::config::{
    AppEnv, DatabaseConfig, KeycloakAdminConfig, LogConfig, WorkerConfig,
};
use medina_infrastructure::keycloak::KeycloakAdmin;
use medina_infrastructure::postgres::{self, PgDirectory, jobs::PgJobQueue};
use medina_infrastructure::{observability, shutdown};
use tokio::sync::watch;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    observability::init_tracing(LogConfig::from_env()?);
    let db = DatabaseConfig::from_env()?;
    let cfg = WorkerConfig::from_env()?;
    let keycloak = KeycloakAdminConfig::from_env(AppEnv::from_env()?)?;
    match &keycloak {
        Some(k) => tracing::info!(url = %k.url, realm = %k.realm, "login emails via Keycloak"),
        None => tracing::info!("login emails disabled: KEYCLOAK_URL is not set"),
    }
    let keycloak = keycloak
        .map(KeycloakAdmin::new)
        .transpose()
        .context("cannot build the Keycloak client")?;

    let pool = postgres::connect(&db)
        .await
        .context("cannot connect to database")?;
    let worker_id = format!("worker-{}", uuid::Uuid::now_v7());

    // Unknown kinds are dead-lettered, never marked successful.
    let runner = JobRunner::new(
        PgJobQueue::new(pool.clone()),
        RunnerConfig {
            worker_id: worker_id.clone(),
            lease: cfg.lease,
            heartbeat: cfg.heartbeat,
            retry: Default::default(),
        },
    )
    // Drafting and batch review of imports, as the person who asked (2d.R7).
    .register(ImportStepHandler::new(PgDirectory::new(pool.clone())))
    // Holds of orders awaiting approval that ran out (BD-08, ADR 0015).
    .register(ReservationExpiryHandler::new(PgDirectory::new(
        pool.clone(),
    )))
    // The finance credit rules: daily at 06:00 Nairobi and after payments, credit notes and
    // write-offs (plan `finance` phase 8.3).
    .register(CreditRulesHandler::new(PgDirectory::new(pool.clone())))
    // Invitation and password-reset emails, sent by Keycloak.
    .register(LoginEmailHandler::new(
        PgDirectory::new(pool.clone()),
        keycloak,
    ));
    // Today's daily run for every organization; each run queues the next day's (once per day).
    if let Err(error) = credit_rules::schedule_today(&PgDirectory::new(pool.clone())).await {
        tracing::error!(%error, "cannot schedule today's credit rules");
    }
    tracing::info!(%worker_id, kinds = ?runner.registered_kinds(), "medina-worker started");

    let (stop_tx, mut stop_rx) = watch::channel(false);
    tokio::spawn(async move {
        shutdown::signal().await;
        let _ = stop_tx.send(true);
    });

    let mut backoff = cfg.poll_interval;
    while !*stop_rx.borrow() {
        let sleep_for = match runner.tick().await {
            Ok(TickOutcome::Idle) => Some(cfg.poll_interval),
            Ok(_) => None, // work was found; look again immediately
            Err(error) => {
                tracing::error!(%error, "job queue error");
                backoff = (backoff * 2).min(Duration::from_secs(60));
                Some(backoff)
            }
        };
        if sleep_for.is_none() || sleep_for == Some(cfg.poll_interval) {
            backoff = cfg.poll_interval;
        }
        if let Some(delay) = sleep_for {
            tokio::select! {
                () = tokio::time::sleep(delay) => {},
                _ = stop_rx.changed() => {},
            }
        }
    }

    pool.close().await;
    tracing::info!("medina-worker stopped");
    Ok(())
}
