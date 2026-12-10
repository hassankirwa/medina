//! Sales invoices from deliveries (plan `finance` phase 7.2): drafts generated from the
//! deliveries not yet on a live invoice, issued (posted) by finance, cancelled while drafts.

use std::collections::BTreeSet;

use medina_domain::finance::entry::EntryDraft;
use medina_domain::finance::invoice::{InvoiceStatus, InvoicingSettings, Rounding};
use medina_domain::finance::money::Money;
use medina_domain::finance::settings::{TaxKind, TaxSettings};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, OrganizationId, SalesInvoiceId, SalesOrderId, UserId,
};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesInvoiceLine {
    pub line_no: i16,
    pub delivery_id: Uuid,
    pub order_line_no: i32,
    pub sku_id: Uuid,
    pub product_id: Uuid,
    pub unit_code: String,
    pub quantity: i64,
    pub unit_price: Decimal,
    pub tax_code: String,
    pub tax_kind: TaxKind,
    pub tax_rate: Option<Decimal>,
    pub net: Money,
    pub vat: Money,
    pub gross: Money,
    pub released_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesInvoice {
    pub id: SalesInvoiceId,
    pub status: InvoiceStatus,
    /// INV-2026-00001, once issued.
    pub code: Option<String>,
    pub order_id: SalesOrderId,
    pub stop_id: Option<Uuid>,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub customer_kra_pin: Option<String>,
    pub site_id: BranchId,
    pub invoice_date: Date,
    pub due_date: Date,
    pub rounding: Rounding,
    pub net: Money,
    pub vat: Money,
    pub gross: Money,
    pub entry_id: Option<FinanceEntryId>,
    pub created_by: UserId,
    pub created_at: OffsetDateTime,
    pub issued_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    pub lines: Vec<SalesInvoiceLine>,
}

pub trait InvoiceStore: Send + Sync {
    /// Drafts invoices from every delivery not on a live invoice line, grouped by the timing
    /// setting, taxed and rounded as the settings say. Generation is serialized per
    /// organization, so concurrent calls make each draft once; a call with nothing new to
    /// invoice makes none. Returns the drafts made (a replay returns the first call's).
    fn generate_drafts(
        &self,
        meta: &CommandMeta,
        invoicing: &InvoicingSettings,
        tax: &TaxSettings,
    ) -> impl Future<Output = AppResult<Vec<SalesInvoiceId>>> + Send;

    /// Issues a draft: refused for a customer whose uploaded balance waits for its opening
    /// invoices (`OPENING_INVOICES_REQUIRED`, Q4); numbers it INV-<year>-<n> and posts `entry`
    /// (its description gets the number) in the same transaction. `None` only answers a replay.
    fn issue_invoice(
        &self,
        meta: &CommandMeta,
        id: SalesInvoiceId,
        expected_version: i32,
        entry: Option<&EntryDraft>,
    ) -> impl Future<Output = AppResult<SalesInvoice>> + Send;

    /// Cancels a draft, freeing its deliveries.
    fn cancel_draft(
        &self,
        meta: &CommandMeta,
        id: SalesInvoiceId,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<SalesInvoice>> + Send;

    fn get_invoice(
        &self,
        organization: OrganizationId,
        id: SalesInvoiceId,
    ) -> impl Future<Output = AppResult<Option<SalesInvoice>>> + Send;

    /// Of `ids`, the products of this organization.
    fn known_products(
        &self,
        organization: OrganizationId,
        ids: &[Uuid],
    ) -> impl Future<Output = AppResult<BTreeSet<Uuid>>> + Send;
}
