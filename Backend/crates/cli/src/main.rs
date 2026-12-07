//! Operator CLI. Uses the same application services and migrations as the API.
//! Every write is audited with actor type `operator_cli`.

#[cfg(test)]
mod agreement_tests;
#[cfg(test)]
mod branch_pricing_tests;
mod customers_seed;
mod demo;
mod prototype;
mod seed;
#[cfg(test)]
mod tasks_tests;

use std::path::PathBuf;

use anyhow::{Context, bail};
use clap::{Parser, Subcommand, ValueEnum};
use medina_application::context::{Actor, CommandMeta};
use medina_application::identity::members::{self, AccessInput};
use medina_application::ports::store::OrganizationStore;
use medina_domain::organization::Code;
use medina_infrastructure::config::{AppEnv, DatabaseConfig};
use medina_infrastructure::postgres::{self, MIGRATOR, PgDirectory};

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
    /// Organization bootstrap.
    Org {
        #[command(subcommand)]
        action: OrgAction,
    },
    /// User bootstrap (normally done through the API by an administrator).
    User {
        #[command(subcommand)]
        action: UserAction,
    },
    /// Development-only helpers. Refused unless APP_ENV=development.
    Dev {
        #[command(subcommand)]
        action: DevAction,
    },
}

#[derive(Subcommand)]
enum MigrateAction {
    /// Apply all pending migrations.
    Run,
    /// List migrations and whether each is applied.
    Status,
}

#[derive(Subcommand)]
enum OrgAction {
    /// Create an organization.
    Create {
        #[arg(long)]
        code: String,
        #[arg(long)]
        name: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum BranchScopeArg {
    All,
    None,
}

#[derive(Subcommand)]
enum UserAction {
    /// Invite a user by email (e.g. the first system administrator). They gain access at
    /// their first Keycloak sign-in with that verified email.
    Invite {
        #[arg(long)]
        org: String,
        #[arg(long)]
        email: String,
        #[arg(long)]
        name: String,
        /// Role code; repeat for several roles.
        #[arg(long = "role", required = true)]
        roles: Vec<String>,
        /// Branch scope: `all` branches or `none` (grant branches later through the API).
        #[arg(long, value_enum, default_value = "none")]
        branches: BranchScopeArg,
    },
}

#[derive(Subcommand)]
enum DevAction {
    /// Create a synthetic organization, branches, locations and users matching the dev
    /// Keycloak realm. Safe to re-run.
    Seed,
    /// The 5 Dec demo (BD-39): runs `seed`, imports the client's product list from a local
    /// file, gives common medicines demo packs and prices, and stocks the main warehouse
    /// and Branch A through purchase orders and receiving. Safe to re-run.
    DemoData {
        /// The product list CSV. Confidential: read from this machine only, never committed.
        #[arg(long, default_value = "../KB/pharmacy_catalog_normalized.csv")]
        catalogue: PathBuf,
    },
}

fn operator() -> Actor {
    let label = std::env::var("USER").unwrap_or_else(|_| "unknown".into());
    Actor::OperatorCli {
        label: format!("cli:{label}"),
    }
}

async fn directory() -> anyhow::Result<PgDirectory> {
    let db = DatabaseConfig::from_env()?;
    let pool = postgres::connect(&db)
        .await
        .context("cannot connect to database")?;
    Ok(PgDirectory::new(pool))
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
        Command::Org {
            action: OrgAction::Create { code, name },
        } => {
            let store = directory().await?;
            let code = Code::parse("code", &code)?;
            let name = medina_domain::organization::display_name("name", &name)?;
            let org = store.create_organization(&code, &name, &operator()).await?;
            println!("created organization {} ({})", org.code, org.id);
        }
        Command::User {
            action:
                UserAction::Invite {
                    org,
                    email,
                    name,
                    roles,
                    branches,
                },
        } => {
            let store = directory().await?;
            let Some(org) = store.find_organization(&org).await? else {
                bail!("organization {org} not found");
            };
            let meta = CommandMeta {
                organization_id: org.id,
                actor: operator(),
                request_id: None,
                idempotency: None,
            };
            let access = AccessInput {
                roles,
                all_branches: matches!(branches, BranchScopeArg::All),
                branch_ids: vec![],
            };
            let member = members::invite_member(&store, &meta, &email, &name, &access).await?;
            println!(
                "invited {} to {} with roles [{}] (user {})",
                member.email,
                org.code,
                member.roles.join(", "),
                member.user_id
            );
        }
        Command::Dev { action } => {
            if AppEnv::from_env()? != AppEnv::Development {
                bail!("refusing to seed: APP_ENV must be 'development'");
            }
            let store = directory().await?;
            seed::run(&store, &operator()).await?;
            if let DevAction::DemoData { catalogue } = action {
                let bytes = std::fs::read(&catalogue)
                    .with_context(|| format!("cannot read {}", catalogue.display()))?;
                let file_name = catalogue
                    .file_name()
                    .and_then(|n| n.to_str())
                    .context("the catalogue path names no file")?;
                let Some(org) = store.find_organization(seed::ORG_CODE).await? else {
                    bail!("organization {} not found after seeding", seed::ORG_CODE);
                };
                let report = demo::run(&store, &org, file_name, &bytes).await?;
                println!("{report}");
            }
        }
    }
    Ok(())
}
