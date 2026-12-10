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

use medina_domain::organization::documents::DocumentDetails;
use std::collections::BTreeMap;

use medina_domain::finance::entry::{EntryDraft, Source};
use medina_domain::finance::invoice::{
    InvoiceError, InvoiceStatus, PostedLine, SaleAccounts, entry_lines,
};
use medina_domain::identity::Permission;
use medina_domain::sales::customers::DocumentStyle;
use medina_domain::shared::ids::SalesInvoiceId;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult};
use crate::finance_settings::{effective_invoicing, effective_tax};
use crate::identity::Principal;
use crate::opening_invoices::RECEIVABLES_ACCOUNT;
use crate::ports::finance::FinanceStore;
use crate::ports::invoicing::{
    InvoiceFilter, InvoiceRecipient, InvoiceStore, InvoiceSummary, ReadyDelivery, ReadyFilter,
    SalesInvoice,
};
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
    // Every invoice carries the seller's registered name and KRA PIN (A4, BD-58 part 3).
    let given = |v: &Option<String>| v.as_deref().is_some_and(|v| !v.trim().is_empty());
    if !given(&tax.registered_name) || !given(&tax.kra_pin) {
        return Err(AppError::Precondition {
            code: "SELLER_DETAILS_MISSING",
            message: "the approved tax settings need the seller's registered name and KRA PIN \
                      before an invoice is issued"
                .into(),
        });
    }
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

/// What one invoice of a bulk issue came to: issued, or refused with the reason.
#[derive(Debug)]
pub struct IssueOutcome {
    pub id: SalesInvoiceId,
    pub result: AppResult<SalesInvoice>,
}

/// The most invoices one bulk issue takes.
pub const BULK_ISSUE_MAX: usize = 100;

/// Issues each draft on its own (Q1: finance issues in bulk): one refused invoice never
/// stops the others. Each is idempotent under the request's key and its own id, so a retry
/// answers the issued ones from the first call and tries the refused ones again. Requires
/// `finance.manage`.
pub async fn issue_many<S: InvoiceStore + SettingsStore + FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    items: &[(SalesInvoiceId, i32)],
) -> AppResult<Vec<IssueOutcome>> {
    principal.require(Permission::FinanceManage)?;
    if items.is_empty() || items.len() > BULK_ISSUE_MAX {
        return Err(AppError::field(
            "invoices",
            format!("1 to {BULK_ISSUE_MAX} invoices"),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    if !items.iter().all(|(id, _)| seen.insert(*id)) {
        return Err(AppError::field("invoices", "an invoice is listed twice"));
    }
    let mut out = Vec::with_capacity(items.len());
    for (id, version) in items {
        let key = IdempotencyKey {
            key: format!("{}:{}", idempotency.key, id.as_uuid()),
            request_hash: idempotency.request_hash.clone(),
        };
        let result = issue_invoice(store, principal, request_id.clone(), key, *id, *version).await;
        out.push(IssueOutcome { id: *id, result });
    }
    Ok(out)
}

/// Invoices, newest first. Requires `finance.read`, `finance.manage` or `finance.approve`; a
/// holder of `finance.credit_note.raise` lists one of their sites (`site_id` required).
pub async fn list_invoices<S: InvoiceStore>(
    store: &S,
    principal: &Principal,
    filter: &InvoiceFilter,
    page: Page,
) -> AppResult<Paged<InvoiceSummary>> {
    // A sales supervisor finds the invoice to credit among one of their sites' (Q2).
    if let Err(e) = require_reader(principal) {
        principal
            .require_somewhere(Permission::FinanceCreditNoteRaise)
            .map_err(|_| e)?;
        let Some(site) = filter.site else {
            return Err(AppError::field(
                "site_id",
                "is required: choose one of your sites",
            ));
        };
        principal.require_at(Permission::FinanceCreditNoteRaise, site)?;
    }
    if let (Some(from), Some(to)) = (filter.from, filter.to)
        && from > to
    {
        return Err(AppError::field("to", "must be on or after `from`"));
    }
    store
        .list_invoices(principal.organization_id(), filter, page)
        .await
}

/// The most deliveries the ready-to-invoice list returns.
pub const READY_MAX: u32 = 500;

/// Deliveries not yet on a live invoice, oldest first (at most [`READY_MAX`]). Requires
/// `finance.read`, `finance.manage` or `finance.approve`.
pub async fn ready_to_invoice<S: InvoiceStore>(
    store: &S,
    principal: &Principal,
    filter: &ReadyFilter,
) -> AppResult<Vec<ReadyDelivery>> {
    require_reader(principal)?;
    store
        .ready_to_invoice(principal.organization_id(), filter, READY_MAX)
        .await
}

/// An invoice with what its document and share links need.
#[derive(Debug, Clone)]
pub struct InvoiceDocument {
    pub invoice: SalesInvoice,
    pub organization_name: String,
    /// The seller's registered name and KRA PIN, from the tax settings (A4). Printed on every
    /// invoice, plain ones too (BD-58 part 3).
    pub seller_name: Option<String>,
    pub seller_kra_pin: Option<String>,
    pub etims_enabled: bool,
    /// The organization's address, contacts and logo for the branded header (`None` until
    /// approved). Never printed on a plain invoice.
    pub documents: Option<DocumentDetails>,
    pub recipient: Option<InvoiceRecipient>,
    /// `mailto:` to the recipient, when they have an email.
    pub email_link: Option<String>,
    /// `https://wa.me/…`, when they have a phone.
    pub whatsapp_link: Option<String>,
}

/// Percent-encodes a query value (RFC 3986 unreserved characters kept).
fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The share message: a plain customer's carries no Medina name (BD-58).
fn share_text(doc: &InvoiceDocument) -> (String, String) {
    let i = &doc.invoice;
    let number = i.code.clone().unwrap_or_else(|| "Draft invoice".into());
    let from = match i.document_style {
        DocumentStyle::Branded => format!(" from {}", doc.organization_name),
        DocumentStyle::Plain => String::new(),
    };
    let subject = format!("Invoice {number}{from}");
    let body = format!(
        "Dear {}, please find invoice {number} for KES {}, due {}.",
        i.customer_name, i.gross, i.due_date
    );
    (subject, body)
}

/// One invoice with its seller details, recipient and share links. Same permissions as
/// [`get_invoice`], or `finance.credit_note.raise` at the invoice's site.
pub async fn invoice_document<S: InvoiceStore + SettingsStore>(
    store: &S,
    principal: &Principal,
    id: SalesInvoiceId,
) -> AppResult<InvoiceDocument> {
    let reader = require_reader(principal);
    let org = principal.organization_id();
    let invoice = match reader {
        Ok(()) => load(store, principal, id).await?,
        // A sales supervisor reads the invoices of their sites to raise credit notes (Q2).
        Err(e) => {
            principal
                .require_somewhere(Permission::FinanceCreditNoteRaise)
                .map_err(|_| e)?;
            let invoice = load(store, principal, id).await?;
            principal.require_at(Permission::FinanceCreditNoteRaise, invoice.site_id)?;
            invoice
        }
    };
    let (organization_name, recipient) = store.invoice_recipient(org, invoice.customer_id).await?;
    let tax = effective_tax(store, org).await.ok().map(|(_, t)| t);
    let etims_enabled = effective_invoicing(store, org)
        .await
        .is_ok_and(|(_, s)| s.etims_enabled);
    let documents = crate::finance_settings::effective_documents(store, org).await?;
    let mut doc = InvoiceDocument {
        invoice,
        organization_name,
        seller_name: tax.as_ref().and_then(|t| t.registered_name.clone()),
        seller_kra_pin: tax.as_ref().and_then(|t| t.kra_pin.clone()),
        etims_enabled,
        documents,
        recipient,
        email_link: None,
        whatsapp_link: None,
    };
    let (subject, body) = share_text(&doc);
    if let Some(r) = &doc.recipient {
        doc.email_link = r.email.as_ref().map(|e| {
            format!(
                "mailto:{e}?subject={}&body={}",
                encoded(&subject),
                encoded(&body)
            )
        });
        doc.whatsapp_link = r.phone.as_ref().map(|p| {
            format!(
                "https://wa.me/{}?text={}",
                p.trim_start_matches('+'),
                encoded(&body)
            )
        });
    }
    Ok(doc)
}

/// Cancels a draft with a reason, freeing its deliveries. Requires `finance.manage`.
pub async fn cancel_draft<S: InvoiceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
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
            &principal.command(request_id, Some(idempotency)),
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
