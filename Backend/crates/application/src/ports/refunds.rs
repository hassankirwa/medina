//! Storage for refunds to customers (plan `finance-revision` section 8, F6; migration
//! `20261226000020_customer_refunds`, ADR 0024).

use std::future::Future;

use medina_domain::finance::money::Money;
use medina_domain::finance::refund::{RefundMethod, RefundStatus};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, FinanceEntryId, FinanceJournalId, FinanceLineId,
    OrganizationId, StatementLineId, UserId,
};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

/// A number or account of the customer's that refunds may be sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundAccount {
    pub id: Uuid,
    pub customer_id: CustomerId,
    /// `mpesa` or `bank`.
    pub kind: RefundMethod,
    pub number: String,
    pub bank_name: Option<String>,
    pub holder_name: String,
    /// The customer's contact with this phone number, if one has it.
    pub contact_name: Option<String>,
    pub added_by: UserId,
    pub added_by_name: String,
    pub added_at: OffsetDateTime,
    pub checked_by_name: Option<String>,
    pub checked_at: Option<OffsetDateTime>,
    pub check_note: Option<String>,
    pub retired_at: Option<OffsetDateTime>,
    pub retire_reason: Option<String>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRefundAccount {
    pub id: Uuid,
    pub customer: CustomerId,
    pub kind: RefundMethod,
    pub number: String,
    pub bank_name: Option<String>,
    pub holder_name: String,
}

/// The statement line that shows a refund leaving, or one that may.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundLine {
    pub line_id: StatementLineId,
    pub line_version: i32,
    pub date: Date,
    pub reference: String,
    pub details: Option<String>,
    pub amount: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refund {
    pub id: Uuid,
    /// RFD-2026-00001.
    pub code: String,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub source_line_id: FinanceLineId,
    /// The receipt (RCP-...) or entry it gives back.
    pub source_document: String,
    pub source_date: Date,
    pub source_method: Option<String>,
    pub source_reference: Option<String>,
    pub payment_id: Option<CustomerPaymentId>,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub amount: Money,
    pub method: RefundMethod,
    pub account: Option<RefundAccount>,
    pub reason: String,
    pub method_reason: Option<String>,
    pub unpaid_reason: Option<String>,
    /// What the customer owes on unpaid invoices now.
    pub unpaid_now: Money,
    pub small_cash: bool,
    pub status: RefundStatus,
    pub requested_by: UserId,
    pub requested_by_name: String,
    pub requested_at: OffsetDateTime,
    pub prepared_by: Option<UserId>,
    pub prepared_by_name: Option<String>,
    pub prepared_at: Option<OffsetDateTime>,
    pub prepare_note: Option<String>,
    pub journal_id: Option<FinanceJournalId>,
    pub journal_name: Option<String>,
    pub approved_by_name: Option<String>,
    pub approved_at: Option<OffsetDateTime>,
    pub approval_note: Option<String>,
    pub paid_by_name: Option<String>,
    pub paid_at: Option<OffsetDateTime>,
    pub paid_on: Option<Date>,
    pub reference: Option<String>,
    pub received_by: Option<String>,
    pub charge: Money,
    pub entry_id: Option<FinanceEntryId>,
    pub closed_by_name: Option<String>,
    pub closed_at: Option<OffsetDateTime>,
    pub close_reason: Option<String>,
    pub returned_by_name: Option<String>,
    pub returned_at: Option<OffsetDateTime>,
    pub return_reason: Option<String>,
    pub reversal_entry_id: Option<FinanceEntryId>,
    /// The statement line it was matched to.
    pub line: Option<RefundLine>,
    /// Open statement lines of exactly its amount on its account, near its date.
    pub suggestions: Vec<RefundLine>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRefund {
    pub id: Uuid,
    pub customer: CustomerId,
    pub source_line: FinanceLineId,
    pub amount: Money,
    pub method: RefundMethod,
    pub account: Option<Uuid>,
    pub reason: String,
    pub method_reason: Option<String>,
    pub unpaid_reason: Option<String>,
    pub small_cash: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RefundFilter {
    pub customer: Option<CustomerId>,
    pub payment: Option<CustomerPaymentId>,
    pub status: Option<RefundStatus>,
    /// Only those asked for, prepared or approved and not yet sent.
    pub open: bool,
    pub branches: Option<Vec<BranchId>>,
}

/// Where the money was handed or sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub on: Date,
    pub reference: Option<String>,
    pub received_by: Option<String>,
    pub charge: Money,
}

/// A refund's next step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefundStep {
    Prepare {
        account: Option<Uuid>,
        journal: FinanceJournalId,
        note: Option<String>,
    },
    /// The director's approval of a prepared refund.
    Approve {
        note: Option<String>,
    },
    /// The head of branch's, of a small cash refund: `limit` holds for all of them one
    /// customer gets in a day.
    ApproveCash {
        journal: FinanceJournalId,
        limit: Money,
        note: Option<String>,
    },
    Reject {
        reason: String,
    },
    Withdraw {
        reason: String,
    },
    Pay(Sent),
    /// It failed or came back on this day.
    Return {
        on: Date,
        reason: String,
    },
}

impl RefundStep {
    /// The idempotency scope: one per step.
    pub fn scope(&self) -> &'static str {
        match self {
            Self::Prepare { .. } => "finance.refund.prepare",
            Self::Approve { .. } | Self::ApproveCash { .. } => "finance.refund.approve",
            Self::Reject { .. } => "finance.refund.reject",
            Self::Withdraw { .. } => "finance.refund.withdraw",
            Self::Pay(_) => "finance.refund.pay",
            Self::Return { .. } => "finance.refund.return",
        }
    }
}

pub const CREATE_SCOPE: &str = "finance.refund.create";

pub trait RefundStore: Send + Sync {
    /// The refund a repeated command already answered with.
    fn replayed_refund(
        &self,
        meta: &CommandMeta,
        scope: &'static str,
    ) -> impl Future<Output = AppResult<Option<Refund>>> + Send;

    /// For each of the customer's payments with money open: the amount received less its
    /// refunds (sent, or asked for).
    fn received_left(
        &self,
        org: OrganizationId,
        customer: CustomerId,
    ) -> impl Future<Output = AppResult<Vec<(FinanceLineId, Money)>>> + Send;

    /// Checks the money again under its lock, then sets it aside.
    fn create_refund(
        &self,
        meta: &CommandMeta,
        refund: &NewRefund,
    ) -> impl Future<Output = AppResult<Refund>> + Send;

    fn step_refund(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: &RefundStep,
    ) -> impl Future<Output = AppResult<Refund>> + Send;

    fn match_refund_line(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        line: StatementLineId,
        line_version: i32,
    ) -> impl Future<Output = AppResult<Refund>> + Send;

    fn unmatch_refund_line(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<Refund>> + Send;

    fn get_refund(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<Refund>>> + Send;

    /// Newest first.
    fn list_refunds(
        &self,
        org: OrganizationId,
        filter: &RefundFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<Refund>>> + Send;

    /// In use first, then retired.
    fn refund_accounts(
        &self,
        org: OrganizationId,
        customer: CustomerId,
    ) -> impl Future<Output = AppResult<Vec<RefundAccount>>> + Send;

    fn get_refund_account(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<RefundAccount>>> + Send;

    fn add_refund_account(
        &self,
        meta: &CommandMeta,
        account: &NewRefundAccount,
    ) -> impl Future<Output = AppResult<RefundAccount>> + Send;

    fn check_refund_account(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        note: &str,
    ) -> impl Future<Output = AppResult<RefundAccount>> + Send;

    fn retire_refund_account(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<RefundAccount>> + Send;
}
