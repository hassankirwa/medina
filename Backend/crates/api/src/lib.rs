//! HTTP layer: routing, DTOs, request context and error mapping.

pub mod bootstrap;
pub mod dto;
pub mod errors;
pub mod extract;
pub mod openapi;
pub mod remittance_pdf;
pub mod routes;

pub use bootstrap::{AppState, router};
