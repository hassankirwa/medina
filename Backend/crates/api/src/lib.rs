//! HTTP layer: routing, DTOs, request context and error mapping.

pub mod bootstrap;
pub mod errors;
pub mod openapi;
pub mod routes;

pub use bootstrap::{AppState, router};
