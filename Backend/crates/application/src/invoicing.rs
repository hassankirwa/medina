//! Sales invoices from deliveries (plan `finance` phase 7.2; gate Q1, Q4; design F1–F3).
//!
//! - Finance generates drafts (`finance.manage`): every delivery not yet on a live invoice
//!   line becomes a line, grouped per hand-over or stop (`per_delivery`) or per completed
//!   order (`per_order_complete`). Generating again makes nothing new; two at once make each
//!   draft once (serialized per organization in the store).
//! - Finance issues a draft (`finance.manage`, Q1: no second approver): INV-<year>-<n>, and
//!   one Sales entry dated the invoice date: Receivables debited with the gross for the
//!   customer with the due date, sales credited by tax kind, VAT output per tax code. A closed
//!   month refuses (`PERIOD_CLOSED`). A customer whose uploaded balance waits for its opening
//!   invoices is held (`OPENING_INVOICES_REQUIRED`, Q4).
//! - A draft is cancelled with a reason; an issued invoice is fixed only by a credit note or
//!   by reversing its entry, which reverses the invoice. Both free the deliveries.

use std::collections::BTreeMap;

use medina_domain::finance::entry::{EntryDraft, Source};
use medina_domain::finance::invoice::{
    InvoiceError, InvoiceStatus, PostedLine, SaleAccounts, entry_lines,
};
use medina_domain::identity::Permission;
use medina_domain::shared::ids::SalesInvoiceId;

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult};
use crate::finance_settings::{effective_invoicing, effective_tax};
use crate::identity::Principal;
use crate::opening_invoices::RECEIVABLES_ACCOUNT;
use crate::ports::finance::FinanceStore;
use crate::ports::invoicing::{InvoiceStore, SalesInvoice};
use crate::ports::settings::SettingsStore;
use crate::supplier_bills::require_reader;

pub const SALES_JOURNAL: &str = "SAL";
pub const SALES_STANDARD_ACCOUNT: &str = "4000";
pub const SALES_ZERO_ACCOUNT: &str = "4010";
pub const SALES_EXEMPT_ACCOUNT: &str = "4020";

/// The precondition an invoice rule breaks, with a stable code.
pub fn invoice_refused(e: InvoiceError) -> AppError {
    let code = match e {
        InvoiceError::NoTaxAccount(_) | InvoiceError::MissingAccount(_) => "INVOICE_ACCOUNTS",
        InvoiceError::UnknownTaxCode(_)
        | InvoiceError::WithholdingCode(_)
        | InvoiceError::NoRate { .. } => "INVOICE_TAX",
        InvoiceError::BadLine | InvoiceError::TooLarge | InvoiceError::Empty => "INVOICE_RULES",
    };
    AppError::Precondition {
        code,
        message: e.to_string(),
    }
}

/// Drafts invoices from the deliveries not yet invoiced. Requires `finance.manage`, approved
/// tax codes and invoicing settings.
pub async fn generate_drafts<S: InvoiceStore + SettingsStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
) -> AppResult<Vec<SalesInvoiceId>> {
    principal.require(Permission::FinanceManage)?;
    let org = principal.organization_id();
    let (_, tax) = effective_tax(store, org).await?;
    let (_, invoicing) = effective_invoicing(store, org).await?;
    store
        .generate_drafts(
            &principal.command(request_id, Some(idempotency)),
            &invoicing,
            &tax,
        )
        .await
}

async fn load<S: InvoiceStore>(
    store: &S,
    principal: &Principal,
    id: SalesInvoiceId,
) -> AppResult<SalesInvoice> {
    store
        .get_invoice(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("invoice"))
}

/// Issues a draft and posts it. Requires `finance.manage`.
pub async fn issue_invoice<S: InvoiceStore + SettingsStore + FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: SalesInvoiceId,
    expected_version: i32,
) -> AppResult<SalesInvoice> {
    principal.require(Permission::FinanceManage)?;
    let org = principal.organization_id();
    let invoice = load(store, principal, id).await?;
    let meta = principal.command(request_id, Some(idempotency));
    if invoice.status != InvoiceStatus::Draft {
        // A replay answers from the first call; anything else is refused by the store.
        return store.issue_invoice(&meta, id, expected_version, None).await;
    }
    let (_, tax) = effective_tax(store, org).await?;
    let missing = |what: &str| AppError::Precondition {
        code: "INVOICE_ACCOUNTS",
        message: format!("{what} is missing from the chart"),
    };
    let chart: BTreeMap<String, _> = store
        .list_accounts(org)
        .await?
        .into_iter()
        .filter(|a| a.active)
        .map(|a| (a.code, a.id))
        .collect();
    let account = |code: &str| chart.get(code).copied().ok_or_else(|| missing(code));
    let accounts = SaleAccounts {
        receivables: account(RECEIVABLES_ACCOUNT)?,
        sales_standard: account(SALES_STANDARD_ACCOUNT)?,
        sales_zero: account(SALES_ZERO_ACCOUNT)?,
        sales_exempt: account(SALES_EXEMPT_ACCOUNT)?,
        chart: chart.clone(),
    };
    let journal = store
        .list_journals(org)
        .await?
        .into_iter()
        .find(|j| j.code == SALES_JOURNAL && j.active)
        .map(|j| j.id)
        .ok_or_else(|| missing("the sales journal"))?;
    let posted: Vec<PostedLine> = invoice
        .lines
        .iter()
        .map(|l| PostedLine {
            tax_code: l.tax_code.clone(),
            kind: l.tax_kind,
            net: l.net,
            vat: l.vat,
        })
        .collect();
    let text = format!("Invoice to {}", invoice.customer_name);
    let lines = entry_lines(
        &posted,
        &tax,
        &accounts,
        invoice.customer_id,
        invoice.due_date,
        &text,
    )
    .map_err(invoice_refused)?;
    let entry = EntryDraft {
        branch: invoice.site_id,
        journal,
        date: invoice.invoice_date,
        source: Source {
            kind: "sales_invoice".into(),
            id: id.as_uuid(),
        },
        description: Some(text),
        approved_by: None,
        lines,
    };
    entry.validate().map_err(|e| AppError::Precondition {
        code: "ENTRY_RULES",
        message: e.to_string(),
    })?;
    store
        .issue_invoice(&meta, id, expected_version, Some(&entry))
        .await
}

/// Cancels a draft with a reason, freeing its deliveries. Requires `finance.manage`.
pub async fn cancel_draft<S: InvoiceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: SalesInvoiceId,
    expected_version: i32,
    reason: &str,
) -> AppResult<SalesInvoice> {
    principal.require(Permission::FinanceManage)?;
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err(AppError::field(
            "reason",
            "is required, at most 500 characters",
        ));
    }
    load(store, principal, id).await?;
    store
        .cancel_draft(
            &principal.command(request_id, None),
            id,
            expected_version,
            reason,
        )
        .await
}

/// One invoice with its lines. Requires `finance.read`, `finance.manage` or `finance.approve`.
pub async fn get_invoice<S: InvoiceStore>(
    store: &S,
    principal: &Principal,
    id: SalesInvoiceId,
) -> AppResult<SalesInvoice> {
    require_reader(principal)?;
    load(store, principal, id).await
}
