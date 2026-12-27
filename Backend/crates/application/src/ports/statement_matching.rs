//! Statement matching store (plan `finance` phase 6; designs F7, F8): imported M-Pesa and bank
//! statement lines, what each was matched to, and the cheque register.

use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    CustomerId, CustomerPaymentId, FinanceJournalId, OrganizationId, StatementImportId,
    StatementLineId, UserId,
};
use time::{Date, OffsetDateTime, Time};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;
use crate::statement_files::{SkippedRow, StatementSource};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStatus {
    Unmatched,
    /// A customer (or a bounced cheque) is proposed; finance confirms it.
    Suggested,
    /// A customer payment stands for the line.
    Matched,
    /// The line returned a cheque: its payment was reversed.
    Bounced,
    /// Not a customer's money (a charge, a transfer), with a reason.
    SetAside,
    /// One side of a transfer between Medina's own accounts (finance F5).
    Transfer,
    /// A refund to a customer leaving the account (F6).
    Refund,
}

impl LineStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unmatched => "unmatched",
            Self::Suggested => "suggested",
            Self::Matched => "matched",
            Self::Bounced => "bounced",
            Self::SetAside => "set_aside",
            Self::Transfer => "transfer",
            Self::Refund => "refund",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "unmatched" => Self::Unmatched,
            "suggested" => Self::Suggested,
            "matched" => Self::Matched,
            "bounced" => Self::Bounced,
            "set_aside" => Self::SetAside,
            "transfer" => Self::Transfer,
            "refund" => Self::Refund,
            _ => return None,
        })
    }
}

/// Why a line was suggested or matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchReason {
    /// A payment with the line's reference was already recorded.
    Reference,
    /// The M-Pesa account reference is the customer's code.
    AccountRef,
    /// The bank details hold the customer's code.
    CodeInDetails,
    /// The payer's phone is one of the customer's contacts.
    Phone,
    /// The bank details hold the customer's name.
    Name,
    /// Money out naming a cheque the customer paid with.
    Bounce,
    /// Finance chose the customer.
    ByHand,
}

impl MatchReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::AccountRef => "account_ref",
            Self::CodeInDetails => "code_in_details",
            Self::Phone => "phone",
            Self::Name => "name",
            Self::Bounce => "bounce",
            Self::ByHand => "by_hand",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "reference" => Self::Reference,
            "account_ref" => Self::AccountRef,
            "code_in_details" => Self::CodeInDetails,
            "phone" => Self::Phone,
            "name" => Self::Name,
            "bounce" => Self::Bounce,
            "by_hand" => Self::ByHand,
            _ => return None,
        })
    }

    /// How sure the match is, in percent.
    pub fn confidence(self) -> i16 {
        match self {
            Self::Reference | Self::AccountRef | Self::CodeInDetails | Self::ByHand => 100,
            Self::Phone | Self::Bounce => 80,
            Self::Name => 60,
        }
    }
}

/// A statement line as imported, with what it was matched to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementLine {
    pub id: StatementLineId,
    pub import_id: StatementImportId,
    pub journal_id: FinanceJournalId,
    pub journal_name: String,
    pub source: StatementSource,
    pub row: u32,
    pub date: Date,
    pub time: Option<Time>,
    pub reference: String,
    pub details: Option<String>,
    pub payer_phone: Option<String>,
    pub payer_name: Option<String>,
    pub account_ref: Option<String>,
    pub amount: Decimal,
    pub status: LineStatus,
    pub customer_id: Option<CustomerId>,
    pub customer_code: Option<String>,
    pub customer_name: Option<String>,
    pub reason: Option<MatchReason>,
    pub confidence: Option<i16>,
    pub payment_id: Option<CustomerPaymentId>,
    /// RCP-2026-00891.
    pub payment_code: Option<String>,
    pub set_aside_reason: Option<String>,
    pub decided_by_name: Option<String>,
    pub decided_at: Option<OffsetDateTime>,
    /// Payments the line was split into (G3), live and undone, oldest first.
    pub parts: Vec<LinePart>,
    pub version: i32,
}

impl StatementLine {
    /// What is still to match: the line less its live parts while unmatched or suggested;
    /// nothing once decided.
    pub fn open_amount(&self) -> Decimal {
        if !matches!(self.status, LineStatus::Unmatched | LineStatus::Suggested) {
            return Decimal::ZERO;
        }
        let live: Decimal = self
            .parts
            .iter()
            .filter(|p| p.undone_at.is_none())
            .map(|p| p.amount)
            .sum();
        self.amount - live
    }

    /// Whether some of it already stands as live parts.
    pub fn partly_matched(&self) -> bool {
        self.parts.iter().any(|p| p.undone_at.is_none())
    }
}

/// One customer's share of a split line: the payment recorded for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinePart {
    pub payment_id: CustomerPaymentId,
    pub payment_code: String,
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub amount: Decimal,
    /// When its payment was reversed as entered in error.
    pub undone_at: Option<OffsetDateTime>,
}

/// A line to keep, with what the import found for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStatementLine {
    pub id: StatementLineId,
    pub row: u32,
    pub date: Date,
    pub time: Option<Time>,
    pub reference: String,
    pub details: Option<String>,
    pub payer_phone: Option<String>,
    pub payer_name: Option<String>,
    pub account_ref: Option<String>,
    pub amount: Decimal,
    pub status: LineStatus,
    pub customer_id: Option<CustomerId>,
    pub reason: Option<MatchReason>,
    pub payment_id: Option<CustomerPaymentId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStatementImport {
    pub id: StatementImportId,
    pub source: StatementSource,
    pub journal_id: FinanceJournalId,
    pub file_name: String,
    pub file_sha256: String,
    pub unreadable: Vec<SkippedRow>,
    pub lines: Vec<NewStatementLine>,
}

/// One imported file and its counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementImport {
    pub id: StatementImportId,
    pub source: StatementSource,
    pub journal_id: FinanceJournalId,
    pub journal_name: String,
    pub file_name: String,
    pub lines_read: u32,
    pub lines_new: u32,
    pub lines_skipped: u32,
    pub unreadable: Vec<SkippedRow>,
    pub imported_by: UserId,
    pub imported_by_name: String,
    pub imported_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineFilter {
    pub journal: Option<FinanceJournalId>,
    pub import: Option<StatementImportId>,
    pub status: Option<LineStatus>,
}

/// A customer a line may be for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateCustomer {
    pub id: CustomerId,
    pub code: String,
    pub name: String,
}

/// A payment already recorded that a line may stand for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidatePayment {
    pub id: CustomerPaymentId,
    pub customer: CandidateCustomer,
    pub reference: String,
    pub amount: Decimal,
    pub cheque: bool,
    pub reversed: bool,
}

/// What the import looks up to match lines, all at once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Candidates {
    /// By code key (`CUS00118`): code or legacy code.
    pub by_code: Vec<(String, CandidateCustomer)>,
    /// By `+2547…` contact phone.
    pub by_phone: Vec<(String, CandidateCustomer)>,
    /// By the index of the details text the name was found in.
    pub by_name: Vec<(usize, CandidateCustomer)>,
    /// Payments by upper-case reference.
    pub payments: Vec<CandidatePayment>,
}

/// A cheque in the register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cheque {
    pub payment_id: CustomerPaymentId,
    pub payment_code: String,
    pub number: String,
    pub bank: Option<String>,
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub amount: Decimal,
    pub received_on: Date,
    pub banked_on: Option<Date>,
    pub cleared_on: Option<Date>,
    /// When the payment was reversed, for either reason.
    pub reversed_at: Option<OffsetDateTime>,
    /// Why it was reversed: only `Bounced` is a bounced cheque.
    pub reversal_kind: Option<crate::ports::customer_payments::ReversalKind>,
    pub version: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChequeStep {
    Banked,
    Cleared,
}

pub trait StatementStore: Send + Sync {
    /// Of these payments, the ones a statement line already stands for: a matched line names
    /// it, or it is a live part of a split line.
    fn payments_on_lines(
        &self,
        organization: OrganizationId,
        payments: &[CustomerPaymentId],
    ) -> impl Future<Output = AppResult<Vec<CustomerPaymentId>>> + Send;

    fn candidates(
        &self,
        organization: OrganizationId,
        code_keys: &[String],
        phones: &[String],
        details: &[String],
        references: &[String],
    ) -> impl Future<Output = AppResult<Candidates>> + Send;

    /// Keeps the file and its new lines (a line already imported on the journal is skipped)
    /// and audits it; returns the import and the lines kept.
    fn save_import(
        &self,
        meta: &CommandMeta,
        import: &NewStatementImport,
    ) -> impl Future<Output = AppResult<(StatementImport, Vec<StatementLine>)>> + Send;

    fn get_import(
        &self,
        organization: OrganizationId,
        id: StatementImportId,
    ) -> impl Future<Output = AppResult<Option<StatementImport>>> + Send;

    /// Newest first.
    fn list_imports(
        &self,
        organization: OrganizationId,
        journal: Option<FinanceJournalId>,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<StatementImport>>> + Send;

    fn get_line(
        &self,
        organization: OrganizationId,
        id: StatementLineId,
    ) -> impl Future<Output = AppResult<Option<StatementLine>>> + Send;

    /// Newest first.
    fn list_lines(
        &self,
        organization: OrganizationId,
        filter: &LineFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<StatementLine>>> + Send;

    /// Links an unmatched or suggested line to a payment recorded earlier (no new entry).
    fn link_line(
        &self,
        meta: &CommandMeta,
        id: StatementLineId,
        expected_version: i32,
        payment: CustomerPaymentId,
        customer: CustomerId,
        reason: MatchReason,
    ) -> impl Future<Output = AppResult<StatementLine>> + Send;

    /// Records one payment per part and matches the line to them, in one transaction under
    /// the command's idempotency key (G3). The line is open at `expected_version`.
    fn split_line(
        &self,
        meta: &CommandMeta,
        id: StatementLineId,
        expected_version: i32,
        parts: &[crate::ports::customer_payments::NewPayment],
    ) -> impl Future<Output = AppResult<StatementLine>> + Send;

    /// Marks a line bounced after its cheque payment was reversed.
    fn bounce_line(
        &self,
        meta: &CommandMeta,
        id: StatementLineId,
        expected_version: i32,
        payment: CustomerPaymentId,
        customer: CustomerId,
    ) -> impl Future<Output = AppResult<StatementLine>> + Send;

    fn set_aside(
        &self,
        meta: &CommandMeta,
        id: StatementLineId,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<StatementLine>> + Send;

    /// Cheques, newest received first; `open`: not yet cleared nor bounced.
    fn cheques(
        &self,
        organization: OrganizationId,
        open: bool,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<Cheque>>> + Send;

    fn cheque_step(
        &self,
        meta: &CommandMeta,
        payment: CustomerPaymentId,
        expected_version: i32,
        step: ChequeStep,
        on: Date,
    ) -> impl Future<Output = AppResult<Cheque>> + Send;
}
