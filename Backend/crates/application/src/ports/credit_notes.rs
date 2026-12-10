//! Credit notes against issued sales invoices (plan `finance` phase 7.5): raised, edited,
//! submitted, approved and posted (CN-YYYY-NNNNN, applied to the invoice or left on account),
//! sent back or cancelled.

use std::collections::BTreeMap;

use medina_domain::finance::credit_note::{
    CreditFigures, CreditNoteStatus, CreditReason, Credited,
};
use medina_domain::finance::entry::EntryDraft;
use medina_domain::finance::money::Money;
use medina_domain::finance::settings::TaxKind;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, OrganizationId, SalesInvoiceId, UserId,
};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditNoteLine {
    pub line_no: i16,
    pub invoice_line_no: i16,
    pub product_name: String,
    pub unit_code: String,
    /// Units credited; 0 for a price correction.
    pub quantity: i64,
    pub net: Money,
    pub vat: Money,
    pub gross: Money,
    pub tax_code: String,
    pub tax_kind: TaxKind,
    pub tax_rate: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditNote {
    pub id: Uuid,
    pub status: CreditNoteStatus,
    /// CN-2026-00001, once posted.
    pub code: Option<String>,
    pub invoice_id: SalesInvoiceId,
    pub invoice_code: Option<String>,
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub site_id: BranchId,
    pub site_name: String,
    pub reason: CreditReason,
    pub note: String,
    pub net: Money,
    pub vat: Money,
    pub gross: Money,
    pub created_by: UserId,
    pub created_by_name: String,
    pub created_at: OffsetDateTime,
    pub submitted_at: Option<OffsetDateTime>,
    pub decided_by: Option<UserId>,
    pub decided_by_name: Option<String>,
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub credit_date: Option<Date>,
    pub entry_id: Option<FinanceEntryId>,
    pub entry_code: Option<String>,
    /// Matched to the invoice when posted; the rest of the gross is on account.
    pub applied: Option<Money>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    /// Empty in lists.
    pub lines: Vec<CreditNoteLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCreditLine {
    pub invoice_line_no: i16,
    pub figures: CreditFigures,
    pub tax_code: String,
    pub tax_kind: TaxKind,
    pub tax_rate: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditNoteDraft {
    pub reason: CreditReason,
    pub note: String,
    pub lines: Vec<NewCreditLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreditNoteFilter {
    pub status: Option<CreditNoteStatus>,
    pub customer: Option<CustomerId>,
    pub invoice: Option<SalesInvoiceId>,
    /// Only notes at these sites (`None`: all).
    pub sites: Option<Vec<BranchId>>,
}

/// A step on a credit note, as the store performs it.
#[derive(Debug, Clone)]
pub enum CreditStep<'a> {
    Submit,
    /// Approves and posts it in one transaction: numbered, `entry` posted on its date, and the
    /// receivable credit matched to the invoice's open line up to what is still due. `None`
    /// only answers a replay.
    Approve {
        entry: Option<&'a EntryDraft>,
        comment: Option<&'a str>,
    },
    SendBack {
        comment: &'a str,
    },
    Cancel {
        reason: &'a str,
    },
}

pub trait CreditNoteStore: Send + Sync {
    /// The note a finished `create_credit_note` returned for this request's idempotency key, if
    /// any (same actor and request, else a conflict); `None` for an unused key.
    fn replayed_credit_note(
        &self,
        meta: &CommandMeta,
    ) -> impl Future<Output = AppResult<Option<CreditNote>>> + Send;

    /// Per invoice line, what notes that are not cancelled or reversed already credit,
    /// leaving out `except` (the note being edited).
    fn credited_on_invoice(
        &self,
        organization: OrganizationId,
        invoice: SalesInvoiceId,
        except: Option<Uuid>,
    ) -> impl Future<Output = AppResult<BTreeMap<i16, Credited>>> + Send;

    /// Saves a draft against an issued invoice. Credit past what is left on an invoice line
    /// (over every live note) is refused (`CREDIT_EXCEEDS_INVOICE`).
    fn create_credit_note(
        &self,
        meta: &CommandMeta,
        invoice: SalesInvoiceId,
        draft: &CreditNoteDraft,
    ) -> impl Future<Output = AppResult<CreditNote>> + Send;

    /// Replaces a draft or sent-back note's reason, note and lines.
    fn update_credit_note(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        draft: &CreditNoteDraft,
    ) -> impl Future<Output = AppResult<CreditNote>> + Send;

    fn step_credit_note(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: CreditStep<'_>,
    ) -> impl Future<Output = AppResult<CreditNote>> + Send;

    fn get_credit_note(
        &self,
        organization: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<CreditNote>>> + Send;

    /// Newest first.
    fn list_credit_notes(
        &self,
        organization: OrganizationId,
        filter: &CreditNoteFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<CreditNote>>> + Send;
}
