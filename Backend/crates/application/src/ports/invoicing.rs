//! Sales invoices from deliveries (plan `finance` phase 7.2): drafts generated from the
//! deliveries not yet on a live invoice, issued (posted) by finance, cancelled while drafts.

use std::collections::BTreeSet;

use medina_domain::finance::entry::EntryDraft;
use medina_domain::finance::invoice::{InvoiceStatus, InvoicingSettings, Rounding};
use medina_domain::finance::money::Money;
use medina_domain::finance::settings::{TaxKind, TaxSettings};
use medina_domain::sales::customers::DocumentStyle;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, OrganizationId, SalesInvoiceId, SalesOrderId, UserId,
};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalesInvoiceLine {
    pub line_no: i16,
    pub delivery_id: Uuid,
    pub order_line_no: i32,
    pub sku_id: Uuid,
    pub product_id: Uuid,
    pub product_name: String,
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
    /// SO-00001 without the prefix.
    pub order_number: i32,
    pub stop_id: Option<Uuid>,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub customer_kra_pin: Option<String>,
    /// Branded or plain, frozen from the customer when drafted (BD-58).
    pub document_style: DocumentStyle,
    pub site_id: BranchId,
    pub site_name: String,
    pub invoice_date: Date,
    pub due_date: Date,
    pub rounding: Rounding,
    pub net: Money,
    pub vat: Money,
    pub gross: Money,
    pub entry_id: Option<FinanceEntryId>,
    /// JE-2026-00001, once issued.
    pub entry_code: Option<String>,
    /// What the customer still owes on it: the open item of its Receivables line, once issued.
    pub balance_due: Option<Money>,
    pub etims: Etims,
    pub created_by: UserId,
    pub created_at: OffsetDateTime,
    pub issued_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    pub lines: Vec<SalesInvoiceLine>,
}

/// eTIMS fields (rule 7): empty while `etims_enabled` is off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Etims {
    pub invoice_no: Option<String>,
    pub cu_serial: Option<String>,
    pub qr: Option<String>,
    pub signed_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InvoiceFilter {
    pub status: Option<InvoiceStatus>,
    pub customer: Option<CustomerId>,
    pub site: Option<BranchId>,
    /// Invoice dates from and to, inclusive.
    pub from: Option<Date>,
    pub to: Option<Date>,
    /// Part of the INV number, the order number or the customer's name or code.
    pub search: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceSummary {
    pub id: SalesInvoiceId,
    pub status: InvoiceStatus,
    pub code: Option<String>,
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub document_style: DocumentStyle,
    pub site_id: BranchId,
    pub site_name: String,
    pub invoice_date: Date,
    pub due_date: Date,
    pub net: Money,
    pub vat: Money,
    pub gross: Money,
    pub balance_due: Option<Money>,
    pub line_count: i64,
    pub version: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadyFilter {
    pub site: Option<BranchId>,
    pub customer: Option<CustomerId>,
    /// Delivery dates from and to, inclusive.
    pub from: Option<Date>,
    pub to: Option<Date>,
}

/// A delivery not on a live invoice line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyDelivery {
    pub delivery_id: Uuid,
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub order_line_no: i32,
    pub delivered_on: Date,
    pub stop_id: Option<Uuid>,
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub site_id: BranchId,
    pub site_name: String,
    pub sku_id: Uuid,
    pub product_name: String,
    pub unit_code: String,
    pub quantity: i64,
    pub unit_price: Decimal,
    /// Whether nothing is left to deliver on the order (what `per_order_complete` waits for).
    pub order_complete: bool,
}

/// Who an invoice is sent to: the customer's contact flagged `receives_invoices`, else the
/// primary contact (accounts first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceRecipient {
    pub name: String,
    pub email: Option<String>,
    /// +2547…
    pub phone: Option<String>,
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

    /// Invoices, newest first.
    fn list_invoices(
        &self,
        organization: OrganizationId,
        filter: &InvoiceFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<InvoiceSummary>>> + Send;

    /// Deliveries not on a live invoice line, oldest first; at most `limit`.
    fn ready_to_invoice(
        &self,
        organization: OrganizationId,
        filter: &ReadyFilter,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<ReadyDelivery>>> + Send;

    /// The organization's name and who the customer's invoices go to.
    fn invoice_recipient(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> impl Future<Output = AppResult<(String, Option<InvoiceRecipient>)>> + Send;

    /// Of `ids`, the products of this organization.
    fn known_products(
        &self,
        organization: OrganizationId,
        ids: &[Uuid],
    ) -> impl Future<Output = AppResult<BTreeSet<Uuid>>> + Send;
}
