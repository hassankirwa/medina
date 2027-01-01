//! Adapters: PostgreSQL, identity provider (OIDC), SMTP mail, configuration, observability.

pub mod config;
pub mod keycloak;
pub mod mail;
pub mod observability;
pub mod oidc;
pub mod postgres;
pub mod shutdown;
