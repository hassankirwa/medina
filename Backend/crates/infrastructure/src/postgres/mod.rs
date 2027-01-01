//! PostgreSQL pool, migrations and adapters.

mod audit;
mod catalogue;
mod collections;
mod costing;
mod counts;
mod credit;
mod credit_notes;
mod credit_rules;
mod customer_hub;
mod customer_import;
mod customer_payments;
mod customers;
mod delivery;
mod employee_import;
mod finance;
mod fulfilment;
mod identity;
mod imports;
mod inventory;
mod invoicing;
pub mod jobs;
mod list_import;
mod login_emails;
mod month_end;
mod names;
mod opening_invoices;
mod organization;
mod payables;
mod payment_runs;
mod pricing;
mod procurement;
mod products;
mod purchase_order_emails;
mod purchase_orders;
pub mod readiness;
mod receivables;
mod receiving;
mod reservations;
mod sales_orders;
mod search;
mod settings;
mod statement_matching;
mod statement_runs;
mod supplier_bills;
mod supplier_import;
mod support;
mod tasks;
mod telesales;
mod transfers;
mod vat_relief;
mod write_offs;

use sqlx::migrate::Migrator;
pub use sqlx::postgres::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::config::DatabaseConfig;

/// Migrations embedded at compile time. Applied by `medina migrate run`, never at API startup.
pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// Postgres implementation of the organization, identity and audit stores.
#[derive(Clone)]
pub struct PgDirectory {
    pool: PgPool,
    /// Whether inviting someone also emails them (Keycloak is set up for it).
    login_emails: bool,
}

impl PgDirectory {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            login_emails: false,
        }
    }

    /// With invitation and password-reset emails on or off; off unless asked.
    pub fn with_login_emails(mut self, on: bool) -> Self {
        self.login_emails = on;
        self
    }

    /// Dev seed only: gives the user with `email` the display name `new` if it still has
    /// the seeded name `old`. No use case renames a user. True when the name changed.
    pub async fn rename_seeded_user(
        &self,
        email: &str,
        old: &str,
        new: &str,
    ) -> Result<bool, sqlx::Error> {
        let done = sqlx::query(
            "UPDATE users SET display_name = $1, version = version + 1, updated_at = now()
             WHERE email = $2 AND display_name = $3",
        )
        .bind(new)
        .bind(email)
        .bind(old)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }
}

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
