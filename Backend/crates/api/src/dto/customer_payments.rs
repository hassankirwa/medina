//! Customer payment shapes (plan `finance` phase 5.2; designs F5, F5s, F5c, F6). Money is a
//! string with two places; dates are `YYYY-MM-DD`.

use medina_application::ports::customer_payments::{
    CustomerOpen, CustomerPayment, OpenInvoice, PaymentMatch, PaymentMethod, PaymentStatus,
    ReversalKind,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CustomerPaymentMethodDto {
    Mpesa,
    BankTransfer,
    Cash,
    Cheque,
}

impl From<PaymentMethod> for CustomerPaymentMethodDto {
    fn from(m: PaymentMethod) -> Self {
        match m {
            PaymentMethod::Mpesa => Self::Mpesa,
            PaymentMethod::BankTransfer => Self::BankTransfer,
            PaymentMethod::Cash => Self::Cash,
            PaymentMethod::Cheque => Self::Cheque,
        }
    }
}

impl From<CustomerPaymentMethodDto> for PaymentMethod {
    fn from(m: CustomerPaymentMethodDto) -> Self {
        match m {
            CustomerPaymentMethodDto::Mpesa => Self::Mpesa,
            CustomerPaymentMethodDto::BankTransfer => Self::BankTransfer,
            CustomerPaymentMethodDto::Cash => Self::Cash,
            CustomerPaymentMethodDto::Cheque => Self::Cheque,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CustomerPaymentStatusDto {
    /// Matched to invoices in full.
    Allocated,
    /// Partly matched; the rest is on account.
    PartAllocated,
    /// Not matched to any invoice.
    OnAccount,
    /// Given back to the customer; none of it is on an invoice.
    Refunded,
    Reversed,
}

impl From<PaymentStatus> for CustomerPaymentStatusDto {
    fn from(s: PaymentStatus) -> Self {
        match s {
            PaymentStatus::Allocated => Self::Allocated,
            PaymentStatus::PartAllocated => Self::PartAllocated,
            PaymentStatus::OnAccount => Self::OnAccount,
            PaymentStatus::Refunded => Self::Refunded,
            PaymentStatus::Reversed => Self::Reversed,
        }
    }
}

impl From<CustomerPaymentStatusDto> for PaymentStatus {
    fn from(s: CustomerPaymentStatusDto) -> Self {
        match s {
            CustomerPaymentStatusDto::Allocated => Self::Allocated,
            CustomerPaymentStatusDto::PartAllocated => Self::PartAllocated,
            CustomerPaymentStatusDto::OnAccount => Self::OnAccount,
            CustomerPaymentStatusDto::Refunded => Self::Refunded,
            CustomerPaymentStatusDto::Reversed => Self::Reversed,
        }
    }
}

/// An invoice of the customer still owed.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerOpenInvoiceDto {
    /// Its Receivables line: what an allocation names.
    pub line_id: Uuid,
    pub entry_id: Uuid,
    /// The invoice's number: an opening invoice's old number, else the entry's code.
    pub document: String,
    pub date: String,
    pub due_date: Option<String>,
    pub amount: String,
    pub balance_due: String,
}

impl From<OpenInvoice> for CustomerOpenInvoiceDto {
    fn from(i: OpenInvoice) -> Self {
        Self {
            line_id: i.line_id.as_uuid(),
            entry_id: i.entry_id.as_uuid(),
            document: i.document,
            date: i.date.to_string(),
            due_date: i.due_date.map(|d| d.to_string()),
            amount: i.amount.to_string(),
            balance_due: i.balance_due.to_string(),
        }
    }
}

/// What a customer owes, oldest first, and has paid on account.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerOpenDto {
    pub invoices: Vec<CustomerOpenInvoiceDto>,
    /// What the open invoices still owe.
    pub owed: String,
    /// Payments not yet matched to an invoice.
    pub on_account: String,
}

impl From<CustomerOpen> for CustomerOpenDto {
    fn from(o: CustomerOpen) -> Self {
        let owed = o
            .invoices
            .iter()
            .fold(medina_domain::finance::money::Money::ZERO, |s, i| {
                s.checked_add(i.balance_due).unwrap_or(s)
            });
        Self {
            invoices: o.invoices.into_iter().map(Into::into).collect(),
            owed: owed.to_string(),
            on_account: o.on_account.to_string(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerPaymentMatchDto {
    pub id: Uuid,
    pub invoice_line_id: Uuid,
    pub document: String,
    pub invoice_date: String,
    pub amount: String,
}

impl From<PaymentMatch> for CustomerPaymentMatchDto {
    fn from(m: PaymentMatch) -> Self {
        Self {
            id: m.id.as_uuid(),
            invoice_line_id: m.invoice_line.as_uuid(),
            document: m.document,
            invoice_date: m.invoice_date.to_string(),
            amount: m.amount.to_string(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WithholdingCertificateDto {
    pub number: String,
    pub date: String,
    pub amount: String,
}

/// A payment from a customer.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerPaymentDto {
    pub id: Uuid,
    /// RCP-2026-00891.
    pub code: String,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub journal_id: Uuid,
    pub journal_name: String,
    pub method: CustomerPaymentMethodDto,
    pub date: String,
    /// The money received.
    pub amount: String,
    /// The M-Pesa code, the bank's reference or the cheque number.
    pub reference: Option<String>,
    pub paid_by: Option<String>,
    pub cheque_bank: Option<String>,
    pub cheque_date: Option<String>,
    pub withholding: Option<WithholdingCertificateDto>,
    pub note: Option<String>,
    pub at_counter: bool,
    /// Matched to invoices.
    pub allocated: String,
    /// Not matched: used against the next invoice.
    pub on_account: String,
    /// Given back to the customer by refunds.
    pub refunded: String,
    pub status: CustomerPaymentStatusDto,
    pub entry_id: Uuid,
    pub entry_code: String,
    pub recorded_by_id: Uuid,
    pub recorded_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub recorded_at: OffsetDateTime,
    pub reversed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub reversed_at: Option<OffsetDateTime>,
    pub reverse_reason: Option<String>,
    /// Why it was reversed; null while it stands.
    pub reversal_kind: Option<PaymentReversalKindDto>,
    pub reversal_entry_id: Option<Uuid>,
    pub reversal_entry_code: Option<String>,
    /// The invoices it is matched to; empty in lists.
    pub matches: Vec<CustomerPaymentMatchDto>,
    pub version: i32,
}

impl From<CustomerPayment> for CustomerPaymentDto {
    fn from(p: CustomerPayment) -> Self {
        Self {
            id: p.id.as_uuid(),
            code: p.code,
            customer_id: p.customer_id.as_uuid(),
            customer_code: p.customer_code,
            customer_name: p.customer_name,
            branch_id: p.branch_id.as_uuid(),
            branch_name: p.branch_name,
            journal_id: p.journal_id.as_uuid(),
            journal_name: p.journal_name,
            method: p.method.into(),
            date: p.date.to_string(),
            amount: p.amount.to_string(),
            reference: p.reference,
            paid_by: p.paid_by,
            cheque_bank: p.cheque_bank,
            cheque_date: p.cheque_date.map(|d| d.to_string()),
            withholding: p.withholding.map(|w| WithholdingCertificateDto {
                number: w.number,
                date: w.date.to_string(),
                amount: w.amount.to_string(),
            }),
            note: p.note,
            at_counter: p.at_counter,
            allocated: p.allocated.to_string(),
            on_account: p.on_account.to_string(),
            refunded: p.refunded.to_string(),
            status: p.status.into(),
            entry_id: p.entry_id.as_uuid(),
            entry_code: p.entry_code,
            recorded_by_id: p.recorded_by.as_uuid(),
            recorded_by_name: p.recorded_by_name,
            recorded_at: p.recorded_at,
            reversed_by_name: p.reversed_by_name,
            reversed_at: p.reversed_at,
            reverse_reason: p.reverse_reason,
            reversal_kind: p.reversal_kind.map(Into::into),
            reversal_entry_id: p.reversal_entry_id.map(|e| e.as_uuid()),
            reversal_entry_code: p.reversal_entry_code,
            matches: p.matches.into_iter().map(Into::into).collect(),
            version: p.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerPaymentPage {
    /// Newest recorded first, without matches.
    pub items: Vec<CustomerPaymentDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CustomerPaymentQuery {
    /// Receipt code, reference, or customer name or code.
    pub search: Option<String>,
    pub method: Option<CustomerPaymentMethodDto>,
    pub status: Option<CustomerPaymentStatusDto>,
    pub customer_id: Option<Uuid>,
    pub branch_id: Option<Uuid>,
    /// `YYYY-MM-DD`, payment date on or after.
    pub from: Option<String>,
    /// `YYYY-MM-DD`, payment date on or before.
    pub to: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CustomerPaymentReferenceQuery {
    /// An M-Pesa code, bank reference or cheque number (case and spaces ignored).
    pub reference: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentAllocationRequest {
    /// An open invoice's `line_id`.
    pub line_id: Uuid,
    pub amount: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CustomerPaymentCreate {
    pub customer_id: Option<Uuid>,
    /// Blank: the customer's home branch. Required at the counter.
    pub branch_id: Option<Uuid>,
    /// Blank: the method's journal (cash: the branch's till).
    pub journal_id: Option<Uuid>,
    /// `mpesa`, `bank_transfer`, `cash` or `cheque`.
    pub method: Option<String>,
    /// `YYYY-MM-DD`; blank: today. Never at the counter.
    pub date: Option<String>,
    pub amount: Option<String>,
    /// The M-Pesa code, the bank's reference or the cheque number; cash has none.
    pub reference: Option<String>,
    pub paid_by: Option<String>,
    pub cheque_bank: Option<String>,
    pub cheque_date: Option<String>,
    pub withholding_number: Option<String>,
    pub withholding_date: Option<String>,
    pub withholding_amount: Option<String>,
    pub note: Option<String>,
    /// Blank: oldest first. Never at the counter.
    pub allocations: Option<Vec<PaymentAllocationRequest>>,
    /// Recorded at a branch counter (`finance.counter`).
    #[serde(default)]
    pub at_counter: bool,
    /// The caller saw the earlier payment with this reference: this is a different one.
    #[serde(default)]
    pub confirm_duplicate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentReallocateRequest {
    pub expected_version: i32,
    /// Blank: oldest first.
    pub allocations: Option<Vec<PaymentAllocationRequest>>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentReverseRequest {
    pub expected_version: i32,
    /// `YYYY-MM-DD`; blank: today.
    pub date: Option<String>,
    /// Why, for example a bounced cheque.
    pub reason: Option<String>,
    /// `bounced` (a cheque returned unpaid) or `entered_in_error`. Required for a cheque;
    /// anything else is entered in error.
    pub kind: Option<String>,
    /// The payment's money is held for orders (balance holds): `true` confirms ending those
    /// holds, so the orders go back to their credit or payment check. Without it the reversal
    /// is refused with `PAYMENT_HAS_HOLDS`, naming the orders.
    #[serde(default)]
    pub release_holds: bool,
}

/// Why a payment was reversed.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaymentReversalKindDto {
    /// A cheque returned unpaid.
    Bounced,
    /// Keyed to the wrong customer, amount or method.
    EnteredInError,
}

impl From<ReversalKind> for PaymentReversalKindDto {
    fn from(k: ReversalKind) -> Self {
        match k {
            ReversalKind::Bounced => Self::Bounced,
            ReversalKind::EnteredInError => Self::EnteredInError,
        }
    }
}
