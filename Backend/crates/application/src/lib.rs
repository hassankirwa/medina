//! Use cases, authorization orchestration and transaction boundaries.
//! Depends on `medina-domain`; infrastructure implements the ports defined here.

pub mod audit;
pub mod catalogue;
pub mod context;
pub mod costing;
pub mod credit;
pub mod customer_hub;
pub mod customer_import;
pub mod customer_payments;
pub mod customers;
pub mod delivery;
pub mod error;
pub mod finance;
pub mod finance_settings;
pub mod fulfilment;
pub mod health;
pub mod identity;
pub mod imports;
pub mod inventory;
pub mod invoicing;
pub mod jobs;
pub mod month_end;
pub mod names;
pub mod opening_invoices;
pub mod organization;
pub mod payables;
pub mod payment_runs;
pub mod ports;
pub mod price_agreements;
pub mod price_import;
pub mod pricing;
pub mod procurement;
pub mod products;
pub mod purchase_orders;
pub mod receivables;
pub mod receiving;
pub mod reservations;
pub mod sales_orders;
pub mod settings;
pub mod statement_files;
pub mod statement_matching;
pub mod supplier_bills;
pub mod tasks;
pub mod telesales;
pub mod transfers;

pub use error::{AppError, AppResult};
