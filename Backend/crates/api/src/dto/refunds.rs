//! Refunds to customers (plan `finance-revision` section 8, F6).

use medina_application::ports::refunds::{Refund, RefundAccount, RefundFilter, RefundLine};
use medina_application::refunds::{
    AccountInput, RefundInput, RefundOptions, RefundSource, SentInput,
};
use medina_domain::finance::refund::{RefundMethod, RefundStatus};
use medina_domain::shared::ids::{CustomerId, CustomerPaymentId, FinanceLineId};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::dto::balance_holds::OverdueItemDto;
use crate::dto::payment_checker::CustomerCreditDto;

/// How the money reaches the customer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RefundMethodDto {
    Mpesa,
    Bank,
    Cash,
}

impl From<RefundMethod> for RefundMethodDto {
    fn from(m: RefundMethod) -> Self {
        match m {
            RefundMethod::Mpesa => Self::Mpesa,
            RefundMethod::Bank => Self::Bank,
            RefundMethod::Cash => Self::Cash,
        }
    }
}

impl From<RefundMethodDto> for RefundMethod {
    fn from(m: RefundMethodDto) -> Self {
        match m {
            RefundMethodDto::Mpesa => Self::Mpesa,
            RefundMethodDto::Bank => Self::Bank,
            RefundMethodDto::Cash => Self::Cash,
        }
    }
}

/// Where a refund stands. Its money is set aside until it is sent or stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RefundStatusDto {
    /// Asked for: finance prepares it, or the head of branch approves a small cash one.
    Requested,
    /// Waiting for the director.
    Prepared,
    /// Waiting to be sent, or handed over.
    Approved,
    /// Sent, posted and matched to the original payment.
    Paid,
    Rejected,
    /// Taken back by who asked.
    Withdrawn,
    /// Sent, but it failed or came back: the money is on the customer's account again.
    Returned,
}

impl From<RefundStatus> for RefundStatusDto {
    fn from(s: RefundStatus) -> Self {
        match s {
            RefundStatus::Requested => Self::Requested,
            RefundStatus::Prepared => Self::Prepared,
            RefundStatus::Approved => Self::Approved,
            RefundStatus::Paid => Self::Paid,
            RefundStatus::Rejected => Self::Rejected,
            RefundStatus::Withdrawn => Self::Withdrawn,
            RefundStatus::Returned => Self::Returned,
        }
    }
}

impl From<RefundStatusDto> for RefundStatus {
    fn from(s: RefundStatusDto) -> Self {
        match s {
            RefundStatusDto::Requested => Self::Requested,
            RefundStatusDto::Prepared => Self::Prepared,
            RefundStatusDto::Approved => Self::Approved,
            RefundStatusDto::Paid => Self::Paid,
            RefundStatusDto::Rejected => Self::Rejected,
            RefundStatusDto::Withdrawn => Self::Withdrawn,
            RefundStatusDto::Returned => Self::Returned,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RefundQuery {
    pub customer_id: Option<Uuid>,
    /// The payment it gives back.
    pub payment_id: Option<Uuid>,
    pub status: Option<RefundStatusDto>,
    /// Only those not yet sent or stopped.
    #[serde(default)]
    pub open: bool,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

impl From<&RefundQuery> for RefundFilter {
    fn from(q: &RefundQuery) -> Self {
        Self {
            customer: q.customer_id.map(CustomerId::from_uuid),
            payment: q.payment_id.map(CustomerPaymentId::from_uuid),
            status: q.status.map(Into::into),
            open: q.open,
            branches: None,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RefundOptionsQuery {
    pub customer_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateRefundRequest {
    pub customer_id: Uuid,
    /// The payment or credit to give back: `line_id` of one of the refund options.
    pub source_line_id: Uuid,
    #[schema(example = "1500.00")]
    pub amount: String,
    pub method: RefundMethodDto,
    /// A saved number or account of the customer's; not for cash.
    pub refund_account_id: Option<Uuid>,
    pub reason: String,
    /// Needed when it is not sent the way the customer paid.
    pub method_reason: Option<String>,
    /// Needed when the customer has unpaid invoices.
    pub unpaid_reason: Option<String>,
}

impl From<&CreateRefundRequest> for RefundInput {
    fn from(r: &CreateRefundRequest) -> Self {
        Self {
            customer: Some(CustomerId::from_uuid(r.customer_id)),
            source_line: Some(FinanceLineId::from_uuid(r.source_line_id)),
            amount: Some(r.amount.clone()),
            method: Some(r.method.into()),
            account: r.refund_account_id,
            reason: Some(r.reason.clone()),
            method_reason: r.method_reason.clone(),
            unpaid_reason: r.unpaid_reason.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PrepareRefundRequest {
    pub expected_version: i32,
    /// Another checked number or account of the same kind; the one asked for when not given.
    pub refund_account_id: Option<Uuid>,
    /// The branch account it leaves from; the branch's own of the refund's kind when not given.
    pub journal_id: Option<Uuid>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ApproveRefundRequest {
    pub expected_version: i32,
    pub note: Option<String>,
}

/// Refuses, withdraws or un-matches a refund, or stops using a saved account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RefundReasonRequest {
    pub expected_version: i32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SendRefundRequest {
    pub expected_version: i32,
    /// The M-Pesa code or bank reference; not for cash.
    #[schema(example = "TLR9KD81QX")]
    pub reference: Option<String>,
    /// `YYYY-MM-DD`; today when not given. Cash is always today.
    pub day: Option<String>,
    /// What M-Pesa or the bank took for sending it.
    pub charge: Option<String>,
    /// Cash: who took it.
    pub received_by: Option<String>,
}

impl From<&SendRefundRequest> for SentInput {
    fn from(r: &SendRefundRequest) -> Self {
        Self {
            reference: r.reference.clone(),
            day: r.day.clone(),
            charge: r.charge.clone(),
            received_by: r.received_by.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReturnRefundRequest {
    pub expected_version: i32,
    /// `YYYY-MM-DD`: when the money came back; today when not given.
    pub day: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MatchRefundLineRequest {
    pub expected_version: i32,
    pub line_id: Uuid,
    pub line_version: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AddRefundAccountRequest {
    /// `mpesa` or `bank`.
    pub kind: RefundMethodDto,
    /// A Kenyan mobile number, or the bank account number.
    #[schema(example = "0712 345 678")]
    pub number: String,
    /// Bank accounts only.
    pub bank_name: Option<String>,
    /// The name it is registered in.
    pub holder_name: String,
}

impl From<&AddRefundAccountRequest> for AccountInput {
    fn from(r: &AddRefundAccountRequest) -> Self {
        Self {
            kind: Some(r.kind.into()),
            number: r.number.clone(),
            bank_name: r.bank_name.clone(),
            holder_name: r.holder_name.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRefundAccountRequest {
    pub expected_version: i32,
    /// How it was checked with the customer.
    #[schema(example = "Called the owner on the number on file")]
    pub note: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RefundAccountDto {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub kind: RefundMethodDto,
    pub number: String,
    pub bank_name: Option<String>,
    pub holder_name: String,
    /// The customer's contact with this phone number, if one has it.
    pub contact_name: Option<String>,
    pub added_by_id: Uuid,
    pub added_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub added_at: OffsetDateTime,
    pub checked_by_name: Option<String>,
    /// Null until someone other than who saved it checked it: refunds wait for that.
    #[serde(with = "time::serde::rfc3339::option")]
    pub checked_at: Option<OffsetDateTime>,
    pub check_note: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub retired_at: Option<OffsetDateTime>,
    pub retire_reason: Option<String>,
    pub version: i32,
}

impl From<RefundAccount> for RefundAccountDto {
    fn from(a: RefundAccount) -> Self {
        Self {
            id: a.id,
            customer_id: a.customer_id.as_uuid(),
            kind: a.kind.into(),
            number: a.number,
            bank_name: a.bank_name,
            holder_name: a.holder_name,
            contact_name: a.contact_name,
            added_by_id: a.added_by.as_uuid(),
            added_by_name: a.added_by_name,
            added_at: a.added_at,
            checked_by_name: a.checked_by_name,
            checked_at: a.checked_at,
            check_note: a.check_note,
            retired_at: a.retired_at,
            retire_reason: a.retire_reason,
            version: a.version,
        }
    }
}

/// A statement line that shows a refund leaving, or one of its amount that may.
#[derive(Debug, Serialize, ToSchema)]
pub struct RefundStatementLineDto {
    pub line_id: Uuid,
    pub line_version: i32,
    pub date: Date,
    pub reference: String,
    pub details: Option<String>,
    pub amount: String,
}

impl From<RefundLine> for RefundStatementLineDto {
    fn from(l: RefundLine) -> Self {
        Self {
            line_id: l.line_id.as_uuid(),
            line_version: l.line_version,
            date: l.date,
            reference: l.reference,
            details: l.details,
            amount: format!("{:.2}", l.amount),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RefundDto {
    pub id: Uuid,
    #[schema(example = "RFD-2026-00001")]
    pub code: String,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    /// The receipt (RCP-...) or credit it gives back.
    pub source_document: String,
    pub source_date: Date,
    /// `mpesa`, `bank_transfer`, `cash` or `cheque`; null when the credit is not a payment.
    pub source_method: Option<String>,
    pub source_reference: Option<String>,
    pub payment_id: Option<Uuid>,
    /// Where the money was received, and leaves from.
    pub branch_id: Uuid,
    pub branch_name: String,
    pub amount: String,
    pub method: RefundMethodDto,
    pub account: Option<RefundAccountDto>,
    pub reason: String,
    /// Why it is not sent the way the customer paid.
    pub method_reason: Option<String>,
    /// Why the money does not go on the customer's unpaid invoices.
    pub unpaid_reason: Option<String>,
    /// What the customer owes on unpaid invoices now.
    pub unpaid_now: String,
    /// Cash within the head of branch's limit when it was asked for.
    pub small_cash: bool,
    pub status: RefundStatusDto,
    pub requested_by_id: Uuid,
    pub requested_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub prepared_by_id: Option<Uuid>,
    pub prepared_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub prepared_at: Option<OffsetDateTime>,
    pub prepare_note: Option<String>,
    pub journal_id: Option<Uuid>,
    /// The account it leaves from.
    pub journal_name: Option<String>,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    pub approval_note: Option<String>,
    pub paid_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub paid_at: Option<OffsetDateTime>,
    pub paid_on: Option<Date>,
    pub reference: Option<String>,
    pub received_by: Option<String>,
    pub charge: String,
    pub entry_id: Option<Uuid>,
    /// Who refused or withdrew it.
    pub closed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub closed_at: Option<OffsetDateTime>,
    pub close_reason: Option<String>,
    pub returned_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub returned_at: Option<OffsetDateTime>,
    pub return_reason: Option<String>,
    pub reversal_entry_id: Option<Uuid>,
    pub line: Option<RefundStatementLineDto>,
    /// Open statement lines of its amount near its date.
    pub suggestions: Vec<RefundStatementLineDto>,
    pub version: i32,
}

impl From<Refund> for RefundDto {
    fn from(r: Refund) -> Self {
        Self {
            id: r.id,
            code: r.code,
            customer_id: r.customer_id.as_uuid(),
            customer_code: r.customer_code,
            customer_name: r.customer_name,
            source_document: r.source_document,
            source_date: r.source_date,
            source_method: r.source_method,
            source_reference: r.source_reference,
            payment_id: r.payment_id.map(|p| p.as_uuid()),
            branch_id: r.branch_id.as_uuid(),
            branch_name: r.branch_name,
            amount: r.amount.to_string(),
            method: r.method.into(),
            account: r.account.map(Into::into),
            reason: r.reason,
            method_reason: r.method_reason,
            unpaid_reason: r.unpaid_reason,
            unpaid_now: r.unpaid_now.to_string(),
            small_cash: r.small_cash,
            status: r.status.into(),
            requested_by_id: r.requested_by.as_uuid(),
            requested_by_name: r.requested_by_name,
            requested_at: r.requested_at,
            prepared_by_id: r.prepared_by.map(|u| u.as_uuid()),
            prepared_by_name: r.prepared_by_name,
            prepared_at: r.prepared_at,
            prepare_note: r.prepare_note,
            journal_id: r.journal_id.map(|j| j.as_uuid()),
            journal_name: r.journal_name,
            approved_by_name: r.approved_by_name,
            approved_at: r.approved_at,
            approval_note: r.approval_note,
            paid_by_name: r.paid_by_name,
            paid_at: r.paid_at,
            paid_on: r.paid_on,
            reference: r.reference,
            received_by: r.received_by,
            charge: r.charge.to_string(),
            entry_id: r.entry_id.map(|e| e.as_uuid()),
            closed_by_name: r.closed_by_name,
            closed_at: r.closed_at,
            close_reason: r.close_reason,
            returned_by_name: r.returned_by_name,
            returned_at: r.returned_at,
            return_reason: r.return_reason,
            reversal_entry_id: r.reversal_entry_id.map(|e| e.as_uuid()),
            line: r.line.map(Into::into),
            suggestions: r.suggestions.into_iter().map(Into::into).collect(),
            version: r.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RefundPage {
    pub items: Vec<RefundDto>,
    pub next_cursor: Option<Uuid>,
}

/// Money of the customer's and what can be refunded of it.
#[derive(Debug, Serialize, ToSchema)]
pub struct RefundSourceDto {
    pub credit: CustomerCreditDto,
    /// Confirmed, not held, and really received.
    pub refundable: String,
    /// The way the customer paid.
    pub preferred_method: Option<RefundMethodDto>,
    /// It was received at a branch where you may ask for refunds.
    pub may_request: bool,
}

impl From<RefundSource> for RefundSourceDto {
    fn from(s: RefundSource) -> Self {
        Self {
            credit: s.credit.into(),
            refundable: s.refundable.to_string(),
            preferred_method: s.preferred.map(Into::into),
            may_request: s.may_request,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RefundOptionsDto {
    pub sources: Vec<RefundSourceDto>,
    /// Unpaid invoices the money could go on instead, oldest first.
    pub unpaid: Vec<OverdueItemDto>,
    pub accounts: Vec<RefundAccountDto>,
    /// Up to this, the head of branch approves cash refunds; null when the director approves
    /// every one.
    pub cash_limit: Option<String>,
}

impl From<RefundOptions> for RefundOptionsDto {
    fn from(o: RefundOptions) -> Self {
        Self {
            sources: o.sources.into_iter().map(Into::into).collect(),
            unpaid: o.unpaid.into_iter().map(Into::into).collect(),
            accounts: o.accounts.into_iter().map(Into::into).collect(),
            cash_limit: o.cash_limit.map(|l| l.to_string()),
        }
    }
}
