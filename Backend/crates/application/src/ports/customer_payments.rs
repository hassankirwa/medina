//! Customer payments store (plan `finance` phase 5.2; designs F5, F5c, F6). The service checks
//! the payment and builds its entry and allocation; the store numbers it, posts the entry,
//! matches the allocation and audits every write in one transaction.

use medina_domain::finance::entry::EntryDraft;
use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, FinanceEntryId, FinanceJournalId, FinanceLineId,
    FinanceMatchId, OrganizationId, StatementLineId, UserId,
};
use time::{Date, OffsetDateTime};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;
use crate::ports::payment_runs::PaymentJournal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentMethod {
    Mpesa,
    BankTransfer,
    Cash,
    Cheque,
}

impl PaymentMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mpesa => "mpesa",
            Self::BankTransfer => "bank_transfer",
            Self::Cash => "cash",
            Self::Cheque => "cheque",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "mpesa" => Self::Mpesa,
            "bank_transfer" => Self::BankTransfer,
            "cash" => Self::Cash,
            "cheque" => Self::Cheque,
            _ => return None,
        })
    }

    /// The journal kind the money goes into: cheques are banked.
    pub fn journal_kind(self) -> &'static str {
        match self {
            Self::Mpesa => "mpesa",
            Self::BankTransfer | Self::Cheque => "bank",
            Self::Cash => "cash",
        }
    }
}

/// A customer a payment can be recorded for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayingCustomer {
    pub id: CustomerId,
    pub code: String,
    pub name: String,
    pub home_branch: Option<BranchId>,
}

/// An invoice of the customer still owed: a debit open item on Receivables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenInvoice {
    pub line_id: FinanceLineId,
    pub entry_id: FinanceEntryId,
    /// The invoice's number: an opening invoice's old number, else the entry's code.
    pub document: String,
    pub date: Date,
    pub due_date: Option<Date>,
    pub amount: Money,
    pub balance_due: Money,
}

/// What a customer owes and has paid on account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerOpen {
    /// Oldest first (due date, then date).
    pub invoices: Vec<OpenInvoice>,
    /// Payments and credits not yet matched to an invoice.
    pub on_account: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Withholding {
    pub number: String,
    pub date: Date,
    pub amount: Money,
}

/// One invoice line a payment settles, and how much of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    pub line: FinanceLineId,
    pub amount: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPayment {
    pub id: CustomerPaymentId,
    pub customer: CustomerId,
    pub branch: BranchId,
    pub journal: FinanceJournalId,
    pub method: PaymentMethod,
    pub date: Date,
    pub amount: Money,
    pub reference: Option<String>,
    pub paid_by: Option<String>,
    pub cheque_bank: Option<String>,
    pub cheque_date: Option<Date>,
    pub withholding: Option<Withholding>,
    pub note: Option<String>,
    pub at_counter: bool,
    /// Its customer line (Receivables, credit) is the last line.
    pub entry: EntryDraft,
    pub allocations: Vec<Allocation>,
    /// The statement line it is recorded from (phase 6), at the version read: matched in the
    /// same transaction.
    pub statement_line: Option<StatementLink>,
}

/// A statement line a payment is recorded from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatementLink {
    pub id: StatementLineId,
    pub expected_version: i32,
    pub reason: crate::ports::statement_matching::MatchReason,
}

/// A live match of a payment to an invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentMatch {
    pub id: FinanceMatchId,
    pub invoice_line: FinanceLineId,
    pub document: String,
    pub invoice_date: Date,
    pub amount: Money,
}

/// Why a payment was reversed. Only a cheque bounces; the bounced-cheque credit rule reads
/// `Bounced` alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReversalKind {
    /// A cheque returned unpaid.
    Bounced,
    /// Keyed to the wrong customer, amount or method.
    EnteredInError,
}

impl ReversalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bounced => "bounced",
            Self::EnteredInError => "entered_in_error",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "bounced" => Some(Self::Bounced),
            "entered_in_error" => Some(Self::EnteredInError),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentStatus {
    Allocated,
    PartAllocated,
    OnAccount,
    /// Nothing is left of it and none of it is on an invoice: it went back to the customer.
    Refunded,
    Reversed,
}

impl PaymentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allocated => "allocated",
            Self::PartAllocated => "part_allocated",
            Self::OnAccount => "on_account",
            Self::Refunded => "refunded",
            Self::Reversed => "reversed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerPayment {
    pub id: CustomerPaymentId,
    /// RCP-2026-00891.
    pub code: String,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub journal_id: FinanceJournalId,
    pub journal_name: String,
    pub method: PaymentMethod,
    pub date: Date,
    pub amount: Money,
    pub reference: Option<String>,
    pub paid_by: Option<String>,
    pub cheque_bank: Option<String>,
    pub cheque_date: Option<Date>,
    pub withholding: Option<Withholding>,
    pub note: Option<String>,
    pub at_counter: bool,
    /// Matched to invoices (0 once reversed).
    pub allocated: Money,
    /// Not matched: used against the next invoice (0 once reversed).
    pub on_account: Money,
    /// Given back to the customer by refunds (F6).
    pub refunded: Money,
    pub status: PaymentStatus,
    pub entry_id: FinanceEntryId,
    pub entry_code: String,
    /// Its customer line, the credit the invoices are matched to.
    pub credit_line: FinanceLineId,
    pub recorded_by: UserId,
    pub recorded_by_name: String,
    pub recorded_at: OffsetDateTime,
    pub reversed_by_name: Option<String>,
    pub reversed_at: Option<OffsetDateTime>,
    pub reverse_reason: Option<String>,
    pub reversal_kind: Option<ReversalKind>,
    pub reversal_entry_id: Option<FinanceEntryId>,
    pub reversal_entry_code: Option<String>,
    /// Empty in lists.
    pub matches: Vec<PaymentMatch>,
    pub version: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PaymentFilter {
    /// Receipt code, reference or customer name or code.
    pub search: Option<String>,
    pub method: Option<PaymentMethod>,
    pub status: Option<PaymentStatus>,
    pub customer: Option<CustomerId>,
    pub branch: Option<BranchId>,
    pub from: Option<Date>,
    pub to: Option<Date>,
    /// Counter staff see their branches only.
    pub within: Option<Vec<BranchId>>,
}

pub trait CustomerPaymentStore: Send + Sync {
    fn paying_customer(
        &self,
        organization: OrganizationId,
        id: CustomerId,
    ) -> impl Future<Output = AppResult<Option<PayingCustomer>>> + Send;

    fn customer_open(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> impl Future<Output = AppResult<CustomerOpen>> + Send;

    /// Active M-Pesa, bank and cash journals with their money accounts.
    fn money_journals(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<PaymentJournal>>> + Send;

    /// Payments recorded with this reference (case and spaces ignored), newest first.
    fn with_reference(
        &self,
        organization: OrganizationId,
        reference: &str,
    ) -> impl Future<Output = AppResult<Vec<CustomerPayment>>> + Send;

    fn record_payment(
        &self,
        meta: &CommandMeta,
        payment: &NewPayment,
    ) -> impl Future<Output = AppResult<CustomerPayment>> + Send;

    /// Undoes the live matches and matches these instead.
    fn reallocate(
        &self,
        meta: &CommandMeta,
        id: CustomerPaymentId,
        expected_version: i32,
        allocations: &[Allocation],
        reason: &str,
    ) -> impl Future<Output = AppResult<CustomerPayment>> + Send;

    /// Undoes the live matches and posts the mirror entry on `date`. Live balance holds on the
    /// payment refuse it (`PAYMENT_HAS_HOLDS`) unless `release_holds`, which ends them first.
    #[allow(clippy::too_many_arguments)]
    fn reverse_payment(
        &self,
        meta: &CommandMeta,
        id: CustomerPaymentId,
        expected_version: i32,
        date: Date,
        reason: &str,
        kind: ReversalKind,
        release_holds: bool,
    ) -> impl Future<Output = AppResult<CustomerPayment>> + Send;

    fn get_payment(
        &self,
        organization: OrganizationId,
        id: CustomerPaymentId,
    ) -> impl Future<Output = AppResult<Option<CustomerPayment>>> + Send;

    /// Newest recorded first, without matches.
    fn list_payments(
        &self,
        organization: OrganizationId,
        filter: &PaymentFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<CustomerPayment>>> + Send;
}
