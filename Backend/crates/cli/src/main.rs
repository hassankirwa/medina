//! Operator CLI. Uses the same application services and migrations as the API.

use anyhow::Context;
use clap::{Parser, Subcommand};
use medina_infrastructure::config::DatabaseConfig;
use medina_infrastructure::postgres::{self, MIGRATOR};

#[derive(Parser)]
#[command(name = "medina", about = "Medina backend operations", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Database migrations.
    Migrate {
        #[command(subcommand)]
        action: MigrateAction,
    },
    /// Print the OpenAPI document as JSON.
    Openapi,
}

#[derive(Subcommand)]
enum MigrateAction {
    /// Apply all pending migrations.
    Run,
    /// List migrations and whether each is applied.
    Status,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    match Cli::parse().command {
        Command::Openapi => {
            let doc = medina_api::openapi::document();
            println!("{}", serde_json::to_string_pretty(&doc)?);
        }
        Command::Migrate { action } => {
            let db = DatabaseConfig::from_env()?;
            let pool = postgres::connect(&db)
                .await
                .context("cannot connect to database")?;
            match action {
                MigrateAction::Run => {
                    MIGRATOR.run(&pool).await.context("migration failed")?;
                    println!("migrations applied");
                }
                MigrateAction::Status => {
                    // A missing migration table means nothing has been applied yet.
                    let applied = postgres::applied_migration_versions(&pool)
                        .await
                        .unwrap_or_default();
                    for m in MIGRATOR.iter() {
                        let mark = if applied.contains(&m.version) {
                            "applied"
                        } else {
                            "pending"
                        };
                        println!("{:<8} {} {}", mark, m.version, m.description);
                    }
                }
            }
            pool.close().await;
        }
    }
    Ok(())
}
