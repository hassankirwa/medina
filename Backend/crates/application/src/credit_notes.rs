//! Credit notes against issued sales invoices (plan `finance` phase 7.5, rule 8, gate Q2).
//!
//! - Raised by a finance officer (`finance.manage`) for any reason, or by a sales supervisor
//!   (`finance.credit_note.raise` at the invoice's site) for damage or a short delivery only.
//! - Each line credits one invoice line: units (damage, short delivery) at the invoice's price,
//!   or an amount (price correction), with the line's frozen tax code and rate. What live notes
//!   credit never passes what was invoiced (`CREDIT_EXCEEDS_INVOICE`).
//! - The maker edits and submits; the director (`finance.approve`) approves or sends back with
//!   a comment, never the maker (`SELF_APPROVAL`; the database holds the same rule). Approval
//!   posts it on today's date: CN-YYYY-NNNNN, Sales credits and VAT output debited,
//!   Receivables credited, matched to the invoice up to what is still due and the rest left
//!   on account, so the customer's credit follows the ledger.
//! - The maker or finance cancels a note not yet posted, with a reason.
//! - Finance readers see every note; a supervisor sees the notes of their sites.

use std::collections::{BTreeMap, BTreeSet};

use medina_domain::finance::credit_note::{
    CreditAccounts, CreditAsk, CreditNoteStatus, CreditReason, Credited, CreditedLine,
    InvoicedLine, MAX_LINES, entry_lines, figures,
};
use medina_domain::finance::entry::{EntryDraft, Source};
use medina_domain::finance::invoice::InvoiceStatus;
use medina_domain::identity::{BranchScope, Permission};
use medina_domain::shared::ids::{BranchId, SalesInvoiceId};
use uuid::Uuid;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::finance_settings::effective_tax;
use crate::identity::Principal;
use crate::invoicing::{SALES_JOURNAL, invoice_refused};
use crate::opening_invoices::{RECEIVABLES_ACCOUNT, today};
use crate::ports::credit_notes::{
    CreditNote, CreditNoteDraft, CreditNoteFilter, CreditNoteStore, CreditStep, NewCreditLine,
};
use crate::ports::finance::FinanceStore;
use crate::ports::invoicing::{InvoiceStore, SalesInvoice};
use crate::ports::settings::SettingsStore;
use crate::supplier_bills::require_reader;

pub const SALES_CREDITS_ACCOUNT: &str = "4090";

fn field_error(field: impl Into<String>, message: impl Into<String>) -> FieldError {
    FieldError {
        field: field.into(),
        message: message.into(),
    }
}

/// One line asked for: the invoice line and units or an amount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditLineInput {
    pub invoice_line_no: i16,
    pub quantity: Option<i64>,
    /// The VAT-exclusive amount, as typed ("150.00").
    pub net: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditNoteInput {
    pub reason: CreditReason,
    pub note: String,
    pub lines: Vec<CreditLineInput>,
}

/// What a credit note step asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditAction {
    Submit,
    Approve,
    SendBack,
    Cancel,
}

/// May raise a note for `reason` on an invoice of `site`: finance for any reason, a holder of
/// `finance.credit_note.raise` there for damage or a short delivery (Q2).
pub fn may_raise(p: &Principal, reason: CreditReason, site: BranchId) -> AppResult<()> {
    if p.access.has(Permission::FinanceManage) {
        return Ok(());
    }
    p.require_at(Permission::FinanceCreditNoteRaise, site)?;
    if reason.credits_units() {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "only finance raises a credit note for a price correction".into(),
        ))
    }
}

/// Finance readers see every note; a raiser sees their sites'.
fn reach(p: &Principal) -> AppResult<Option<Vec<BranchId>>> {
    if require_reader(p).is_ok() {
        return Ok(None);
    }
    p.require_somewhere(Permission::FinanceCreditNoteRaise)?;
    Ok(match p.access.branch_scope() {
        BranchScope::All => None,
        BranchScope::Only(sites) => Some(sites.iter().copied().collect()),
    })
}

fn sees(p: &Principal, site: BranchId) -> AppResult<bool> {
    Ok(match reach(p)? {
        None => true,
        Some(sites) => sites.contains(&site),
    })
}

/// The invoice's lines as figures, refusing anything but an issued invoice.
async fn issued<S: InvoiceStore>(
    store: &S,
    p: &Principal,
    id: SalesInvoiceId,
) -> AppResult<SalesInvoice> {
    let invoice = store
        .get_invoice(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("invoice"))?;
    if invoice.status != InvoiceStatus::Issued {
        return Err(AppError::InvalidState(format!(
            "a {} invoice can't be credited; only an issued one",
            invoice.status
        )));
    }
    Ok(invoice)
}

/// Checks the input against the invoice: all errors at once, each field named.
fn draft_of(
    input: &CreditNoteInput,
    invoice: &SalesInvoice,
    credited: &BTreeMap<i16, Credited>,
) -> AppResult<CreditNoteDraft> {
    let mut errors = Vec::new();
    let note = input.note.trim();
    if note.is_empty() || note.chars().count() > 1000 {
        errors.push(field_error("note", "is required, at most 1000 characters"));
    }
    if input.lines.is_empty() || input.lines.len() > MAX_LINES {
        errors.push(field_error("lines", format!("1 to {MAX_LINES} lines")));
    }
    let by_no: BTreeMap<i16, _> = invoice.lines.iter().map(|l| (l.line_no, l)).collect();
    let mut seen = BTreeSet::new();
    let mut lines = Vec::with_capacity(input.lines.len());
    for (i, l) in input.lines.iter().enumerate() {
        let at = |f: &str| format!("lines[{i}].{f}");
        let Some(line) = by_no.get(&l.invoice_line_no) else {
            errors.push(field_error(
                at("invoice_line_no"),
                "is not a line of the invoice",
            ));
            continue;
        };
        if !seen.insert(l.invoice_line_no) {
            errors.push(field_error(
                at("invoice_line_no"),
                "is credited twice on this note",
            ));
            continue;
        }
        let net = match l
            .net
            .as_deref()
            .map(|n| medina_domain::finance::money::Money::parse("net", n))
        {
            None => None,
            Some(Ok(n)) => Some(n),
            Some(Err(_)) => {
                errors.push(field_error(at("net"), "must be an amount such as 150.00"));
                continue;
            }
        };
        let ask = CreditAsk {
            quantity: l.quantity,
            net,
        };
        let invoiced = InvoicedLine {
            quantity: line.quantity,
            unit_price: line.unit_price,
            net: line.net,
            vat: line.vat,
            rate: line.tax_rate,
            credited: credited
                .get(&l.invoice_line_no)
                .copied()
                .unwrap_or_default(),
        };
        match figures(input.reason, ask, invoiced) {
            Ok(f) if f.quantity > line.quantity || f.net > line.net => {
                errors.push(field_error(at("quantity"), "is more than the invoice line"))
            }
            Ok(f) => lines.push(NewCreditLine {
                invoice_line_no: l.invoice_line_no,
                figures: f,
                tax_code: line.tax_code.clone(),
                tax_kind: line.tax_kind,
                tax_rate: line.tax_rate,
            }),
            Err(e) => errors.push(field_error(
                at(if input.reason.credits_units() {
                    "quantity"
                } else {
                    "net"
                }),
                e.to_string(),
            )),
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    Ok(CreditNoteDraft {
        reason: input.reason,
        note: note.to_owned(),
        lines,
    })
}

/// Raises a draft credit note on an issued invoice.
pub async fn raise<S: CreditNoteStore + InvoiceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    invoice: SalesInvoiceId,
    input: &CreditNoteInput,
) -> AppResult<CreditNote> {
    let meta = p.command(request_id, Some(idempotency));
    // A retry answers from the first call, even if the invoice has changed since.
    if let Some(note) = store.replayed_credit_note(&meta).await? {
        return Ok(note);
    }
    let inv = issued(store, p, invoice).await?;
    may_raise(p, input.reason, inv.site_id)?;
    let credited = store
        .credited_on_invoice(p.organization_id(), invoice, None)
        .await?;
    let draft = draft_of(input, &inv, &credited)?;
    store.create_credit_note(&meta, invoice, &draft).await
}

async fn load<S: CreditNoteStore>(store: &S, p: &Principal, id: Uuid) -> AppResult<CreditNote> {
    let note = store
        .get_credit_note(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("credit note"))?;
    if !sees(p, note.site_id)? {
        return Err(AppError::NotFound("credit note"));
    }
    Ok(note)
}

fn require_maker(p: &Principal, note: &CreditNote) -> AppResult<()> {
    if p.user_id == note.created_by {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "only the person who raised the credit note changes or submits it".into(),
        ))
    }
}

/// Edits a draft or sent-back note: its reason, note and lines. Only its maker.
pub async fn update<S: CreditNoteStore + InvoiceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    id: Uuid,
    expected_version: i32,
    input: &CreditNoteInput,
) -> AppResult<CreditNote> {
    let note = load(store, p, id).await?;
    require_maker(p, &note)?;
    if !note.status.editable() {
        return Err(AppError::InvalidState(format!(
            "a {} credit note can't be edited",
            note.status
        )));
    }
    let inv = issued(store, p, note.invoice_id).await?;
    may_raise(p, input.reason, inv.site_id)?;
    let credited = store
        .credited_on_invoice(p.organization_id(), note.invoice_id, Some(id))
        .await?;
    let draft = draft_of(input, &inv, &credited)?;
    store
        .update_credit_note(&p.command(request_id, None), id, expected_version, &draft)
        .await
}

/// The posting entry of a note being approved, dated today.
async fn posting<S: CreditNoteStore + SettingsStore + FinanceStore>(
    store: &S,
    p: &Principal,
    note: &CreditNote,
) -> AppResult<EntryDraft> {
    let org = p.organization_id();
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
    let accounts = CreditAccounts {
        receivables: account(RECEIVABLES_ACCOUNT)?,
        sales_credits: account(SALES_CREDITS_ACCOUNT)?,
        chart: chart.clone(),
    };
    let journal = store
        .list_journals(org)
        .await?
        .into_iter()
        .find(|j| j.code == SALES_JOURNAL && j.active)
        .map(|j| j.id)
        .ok_or_else(|| missing("the sales journal"))?;
    let credited: Vec<CreditedLine> = note
        .lines
        .iter()
        .map(|l| CreditedLine {
            tax_code: l.tax_code.clone(),
            kind: l.tax_kind,
            net: l.net,
            vat: l.vat,
        })
        .collect();
    let text = format!(
        "Credit to {} on {}",
        note.customer_name,
        note.invoice_code.as_deref().unwrap_or("an invoice")
    );
    let lines = entry_lines(&credited, &tax, &accounts, note.customer_id, &text)
        .map_err(invoice_refused)?;
    let entry = EntryDraft {
        branch: note.site_id,
        journal,
        date: today(),
        source: Source {
            kind: "credit_note".into(),
            id: note.id,
        },
        description: Some(text),
        // The director posts what they approve; the note records the decision.
        approved_by: None,
        lines,
    };
    entry.validate().map_err(|e| AppError::Precondition {
        code: "ENTRY_RULES",
        message: e.to_string(),
    })?;
    Ok(entry)
}

/// Submits, approves (posts), sends back or cancels a credit note.
#[allow(clippy::too_many_arguments)]
pub async fn step<S: CreditNoteStore + SettingsStore + FinanceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    action: CreditAction,
    comment: Option<&str>,
) -> AppResult<CreditNote> {
    let note = load(store, p, id).await?;
    let meta = p.command(request_id, Some(idempotency));
    let comment = comment.map(str::trim).filter(|c| !c.is_empty());
    if comment.is_some_and(|c| c.chars().count() > 1000) {
        return Err(AppError::field("comment", "at most 1000 characters"));
    }
    match action {
        CreditAction::Submit => {
            require_maker(p, &note)?;
            store
                .step_credit_note(&meta, id, expected_version, CreditStep::Submit)
                .await
        }
        CreditAction::Approve | CreditAction::SendBack => {
            p.require(Permission::FinanceApprove)?;
            if p.user_id == note.created_by {
                return Err(AppError::SelfApproval);
            }
            if action == CreditAction::SendBack {
                let comment = comment
                    .ok_or_else(|| AppError::field("comment", "is required: say what to change"))?;
                return store
                    .step_credit_note(
                        &meta,
                        id,
                        expected_version,
                        CreditStep::SendBack { comment },
                    )
                    .await;
            }
            if note.status != CreditNoteStatus::AwaitingApproval {
                // A replay answers from the first call; anything else is refused by the store.
                return store
                    .step_credit_note(
                        &meta,
                        id,
                        expected_version,
                        CreditStep::Approve {
                            entry: None,
                            comment,
                        },
                    )
                    .await;
            }
            let entry = posting(store, p, &note).await?;
            store
                .step_credit_note(
                    &meta,
                    id,
                    expected_version,
                    CreditStep::Approve {
                        entry: Some(&entry),
                        comment,
                    },
                )
                .await
        }
        CreditAction::Cancel => {
            if p.user_id != note.created_by {
                p.require(Permission::FinanceManage)?;
            }
            let reason = comment.ok_or_else(|| AppError::field("comment", "is required: why"))?;
            if reason.chars().count() > 500 {
                return Err(AppError::field("comment", "at most 500 characters"));
            }
            store
                .step_credit_note(&meta, id, expected_version, CreditStep::Cancel { reason })
                .await
        }
    }
}

pub async fn get<S: CreditNoteStore>(store: &S, p: &Principal, id: Uuid) -> AppResult<CreditNote> {
    load(store, p, id).await
}

pub async fn list<S: CreditNoteStore>(
    store: &S,
    p: &Principal,
    filter: &CreditNoteFilter,
    page: Page,
) -> AppResult<Paged<CreditNote>> {
    let mut filter = filter.clone();
    filter.sites = reach(p)?;
    store
        .list_credit_notes(p.organization_id(), &filter, page)
        .await
}
