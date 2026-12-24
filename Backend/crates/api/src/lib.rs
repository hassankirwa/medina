//! HTTP layer: routing, DTOs, request context and error mapping.

pub mod barcode;
pub mod bootstrap;
pub mod dto;
pub mod errors;
pub mod extract;
pub mod invoice_pdf;
pub mod label_pdf;
pub mod openapi;
pub mod pdf_image;
pub mod pdf_layout;
pub mod purchase_order_pdf;
pub mod remittance_pdf;
pub mod routes;

pub use bootstrap::{AppState, router};
