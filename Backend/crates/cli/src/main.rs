//! Operator CLI. Uses the same application services and migrations as the API.
//! Every write is audited with actor type `operator_cli`.

#[cfg(test)]
mod agreement_tests;
mod branch_import;
#[cfg(test)]
mod branch_pricing_tests;
mod customers_seed;
mod demo;
mod demo_finance;
mod demo_seed;
#[cfg(test)]
mod demo_seed_tests;
mod gs1_demo;
mod hq_bins;
mod phone_sim;
mod prototype;
mod seed;
#[cfg(test)]
mod tasks_tests;
mod uat_seed;
mod uat_users;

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
    /// GS1 warehouse plan helpers (`GS1-Medina`).
    Gs1 {
        #[command(subcommand)]
        action: Gs1Action,
    },
    /// Acts as a payment checker phone (finance revision F2) until the Android app passes
    /// the one-phone test: pair with the director's code, check in, send messages.
    PhoneSim {
        #[command(subcommand)]
        action: phone_sim::PhoneSimAction,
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
    /// Create branches, each with a location to hold stock, from a CSV file with the columns
    /// `code,name,kind` (kind: `main_warehouse` or `branch`). Safe to re-run: branches
    /// already there are left as they are. Codes cannot change later.
    ImportBranches {
        #[arg(long)]
        org: String,
        #[arg(long)]
        file: PathBuf,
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
enum Gs1Action {
    /// Generate the plan's HQ planning layout (section 6: 2,101 bins) at the main warehouse.
    /// Codes already there are kept; no stock moves. Safe to re-run.
    HqBins {
        /// Organization code.
        #[arg(long, default_value = "MEDINA")]
        org: String,
        /// Count only; make nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Give the 12 sites of warehouse plan section 5 their demo codes (prefix 952, DEMO-
    /// licences). Compliance details only: no stock, users or sample data. Sites already set
    /// are kept. Refused once the organization is live. Safe to re-run.
    DemoSeed {
        /// Organization code.
        #[arg(long, default_value = "MEDINA")]
        org: String,
        /// Which branch is which site where the codes differ, such as `--map BR-A=MSA`.
        #[arg(long)]
        map: Vec<String>,
        /// Create a branch for each site that has none (code and name of
        /// deploy/branches/medina.csv; NAIROBI for the Nairobi branch).
        #[arg(long)]
        create_missing: bool,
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
    /// Everything in one command: runs `seed` and `demo-data`, then adds sales and finance
    /// demo data (selling prices, customers, orders at every stage from draft to delivered,
    /// invoices, payments, supplier bills, a bank statement). Safe to re-run.
    DemoSeed {
        /// The product list CSV. Confidential: read from this machine only, never committed.
        #[arg(long, default_value = "../KB/pharmacy_catalog_normalized.csv")]
        catalogue: PathBuf,
        /// Leave the product list out: the sales and finance data then use only the four
        /// synthetic products of `seed`. For a machine without the confidential file.
        #[arg(long)]
        no_catalogue: bool,
    },
    /// For user acceptance testing: runs `uat-users`, then adds 50 real medicines as sold
    /// in Kenya (composition, brand, pack, storage, PPB number where known) with TEST stock
    /// and prices, recorded as the UAT staff's work. Safe to re-run.
    UatSeed,
    /// For user acceptance testing: runs `seed`, then invites the UAT staff (fictional
    /// people at Nairobi, Mombasa, Kisumu and head office), names the branches after their
    /// towns (BR-A Mombasa, BR-B Kisumu, as the sample customers are) and drops "(dev)" and
    /// "(demo)" from the sample names. Their Keycloak accounts are in the dev realm. Safe to
    /// re-run.
    UatUsers,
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
        Command::Org {
            action: OrgAction::ImportBranches { org, file },
        } => {
            let bytes =
                std::fs::read(&file).with_context(|| format!("cannot read {}", file.display()))?;
            let rows = branch_import::parse(&bytes)?;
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
            let report = branch_import::run(&store, &meta, &rows).await?;
            for code in &report.created {
                println!("created  {code}");
            }
            for code in &report.existing {
                println!("exists   {code}");
            }
            for code in &report.locations {
                println!("location {code}");
            }
            println!(
                "{} branches created, {} already there, {} locations created",
                report.created.len(),
                report.existing.len(),
                report.locations.len()
            );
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
        Command::PhoneSim { action } => {
            let store = directory().await?;
            phone_sim::run(&store, action).await?;
        }
        Command::Gs1 {
            action:
                Gs1Action::DemoSeed {
                    org,
                    map,
                    create_missing,
                },
        } => {
            let map = gs1_demo::parse_map(&map)?;
            let store = directory().await?;
            let Some(found) = store.find_organization(&org).await? else {
                bail!("organization {org} not found");
            };
            let report = gs1_demo::run(&store, &found, &operator(), &map, create_missing).await?;
            println!("{report}");
        }
        Command::Gs1 {
            action: Gs1Action::HqBins { org, dry_run },
        } => {
            let store = directory().await?;
            let Some(found) = store.find_organization(&org).await? else {
                bail!("organization {org} not found");
            };
            let (outcome, total) = hq_bins::run(&store, &found, &operator(), dry_run).await?;
            println!(
                "HQ layout: {total} bins; created {}, already there {}{}",
                outcome.created,
                outcome.already_there,
                if dry_run { " (dry run)" } else { "" }
            );
        }
        Command::Dev { action } => {
            if AppEnv::from_env()? != AppEnv::Development {
                bail!("refusing to seed: APP_ENV must be 'development'");
            }
            let store = directory().await?;
            seed::run(&store, &operator()).await?;
            if matches!(action, DevAction::UatSeed | DevAction::UatUsers) {
                let Some(org) = store.find_organization(seed::ORG_CODE).await? else {
                    bail!("organization {} not found after seeding", seed::ORG_CODE);
                };
                let pool = postgres::connect(&DatabaseConfig::from_env()?)
                    .await
                    .context("cannot connect to database")?;
                uat_users::run(&store, &pool, &org, &operator()).await?;
                if matches!(action, DevAction::UatSeed) {
                    println!("{}", uat_seed::run(&store, &org).await?);
                }
                println!("dev uat seed complete");
                return Ok(());
            }
            let (catalogue, sales) = match action {
                DevAction::Seed | DevAction::UatSeed | DevAction::UatUsers => (None, false),
                DevAction::DemoData { catalogue } => (Some(catalogue), false),
                DevAction::DemoSeed {
                    catalogue,
                    no_catalogue,
                } => ((!no_catalogue).then_some(catalogue), true),
            };
            if catalogue.is_some() || sales {
                let Some(org) = store.find_organization(seed::ORG_CODE).await? else {
                    bail!("organization {} not found after seeding", seed::ORG_CODE);
                };
                let mut stocked = Vec::new();
                if let Some(catalogue) = catalogue {
                    let bytes = std::fs::read(&catalogue)
                        .with_context(|| format!("cannot read {}", catalogue.display()))?;
                    let file_name = catalogue
                        .file_name()
                        .and_then(|n| n.to_str())
                        .context("the catalogue path names no file")?;
                    let report = demo::run(&store, &org, file_name, &bytes).await?;
                    println!("{report}");
                    stocked = report.stocked_at_main;
                }
                if sales {
                    let report = demo_seed::run(&store, &org, &stocked).await?;
                    println!("{report}");
                    println!("dev demo-seed complete");
                }
            }
        }
    }
    Ok(())
}
