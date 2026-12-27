//! The payment checker and confirmed money (finance revision F2, 4.1, 4.5, 5A).

use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, FinanceLineId, OrganizationId, PaymentCheckerDeviceId,
    PaymentMessagePatternId, PaymentReceiptId, UnreadPaymentMessageId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime, PrimitiveDateTime, Time};

use crate::context::CommandMeta;
use crate::error::AppResult;
use crate::ports::customer_payments::{NewPayment, PaymentMethod};

/// Which of a branch's accounts received the money (plan 5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    MpesaTill,
    GulfBank,
}

impl AccountKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MpesaTill => "mpesa_till",
            Self::GulfBank => "gulf_bank",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "mpesa_till" => Some(Self::MpesaTill),
            "gulf_bank" => Some(Self::GulfBank),
            _ => None,
        }
    }

    /// How a payment into this account is recorded: a till takes M-Pesa; the Gulf account,
    /// paid through the paybill, is a bank transfer with the M-Pesa code as its reference.
    pub fn method(self) -> PaymentMethod {
        match self {
            Self::MpesaTill => PaymentMethod::Mpesa,
            Self::GulfBank => PaymentMethod::BankTransfer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceStatus {
    Proposed,
    Approved,
    Paired,
    Cancelled,
}

impl DeviceStatus {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "proposed" => Some(Self::Proposed),
            "approved" => Some(Self::Approved),
            "paired" => Some(Self::Paired),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckerDevice {
    pub id: PaymentCheckerDeviceId,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub label: String,
    pub status: DeviceStatus,
    pub opens_at: Time,
    pub closes_at: Time,
    pub proposed_by: UserId,
    pub proposed_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub proposed_at: OffsetDateTime,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub pairing_expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub paired_at: Option<OffsetDateTime>,
    pub app_version: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_seen_at: Option<OffsetDateTime>,
    /// Paired, inside the branch's opening hours, and not heard from for ten minutes.
    pub silent: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
}

#[derive(Debug, Clone)]
pub struct NewDevice {
    pub id: PaymentCheckerDeviceId,
    pub branch: BranchId,
    pub label: String,
    pub opens_at: Time,
    pub closes_at: Time,
}

/// What the director's approval returns: the one-time code to type on the phone, shown once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceApproval {
    pub device: CheckerDevice,
    pub pairing_code: String,
}

/// A phone acting with its own token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSession {
    pub organization: OrganizationId,
    pub device: PaymentCheckerDeviceId,
    pub branch: BranchId,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub sender: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagePattern {
    pub id: PaymentMessagePatternId,
    pub name: String,
    pub sender: String,
    pub account_kind: AccountKind,
    pub pattern: String,
    /// `dmy`, `mdy` or `ymd`.
    pub date_order: String,
    pub active: bool,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub struct PatternValues {
    pub name: String,
    pub sender: String,
    pub account_kind: AccountKind,
    pub pattern: String,
    pub date_order: String,
    pub active: bool,
}

/// What the phone is told to read: its branch, senders and patterns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceConfig {
    pub device_id: PaymentCheckerDeviceId,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub senders: Vec<String>,
    pub patterns: Vec<MessagePattern>,
}

/// A receipt read from a message, to record.
#[derive(Debug, Clone)]
pub struct NewReceipt {
    pub id: PaymentReceiptId,
    pub client_message_id: String,
    pub account_kind: AccountKind,
    pub account_ref: Option<String>,
    pub code: Option<String>,
    pub amount: Money,
    /// The time in the message, in the branch's own time; blank: when the phone got it.
    pub at_local: Option<PrimitiveDateTime>,
    pub received_at: OffsetDateTime,
    pub payer: Option<String>,
    pub pattern: PaymentMessagePatternId,
}

#[derive(Debug, Clone)]
pub struct NewUnread {
    pub id: UnreadPaymentMessageId,
    pub client_message_id: String,
    pub sender: String,
    pub text: String,
    pub received_at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageOutcome {
    /// A new receipt.
    Recorded,
    /// Kept for finance: no pattern read it.
    NotUnderstood,
    /// Sent before (same message id or same M-Pesa code): nothing new.
    AlreadyHad,
    /// Not an approved sender: refused and not stored.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageResult {
    pub client_message_id: String,
    pub outcome: MessageOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptStatus {
    Waiting,
    Confirmed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub id: PaymentReceiptId,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub account_kind: AccountKind,
    pub account_ref: Option<String>,
    pub source: String,
    /// Hidden from sellers (5A.4.2): only finance sees it.
    pub code: Option<String>,
    pub amount: Money,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
    /// The day it arrived, in the branch's own time.
    pub received_on: Date,
    pub payer_name: Option<String>,
    pub status: ReceiptStatus,
    pub customer_id: Option<CustomerId>,
    pub customer_name: Option<String>,
    pub payment_id: Option<CustomerPaymentId>,
    pub payment_code: Option<String>,
    pub confirmed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub confirmed_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadMessage {
    pub id: UnreadPaymentMessageId,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub device_label: String,
    pub sender: String,
    pub text: String,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
    pub resolved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub resolved_at: Option<OffsetDateTime>,
    pub resolve_note: Option<String>,
}

/// A seller's code check, ready to record: what was tried, and the payment to record from the
/// receipt when one was found waiting.
#[derive(Debug, Clone)]
pub struct CodeCheck {
    pub branch: BranchId,
    pub customer: CustomerId,
    pub code: Option<String>,
    pub receipt: Option<(PaymentReceiptId, NewPayment)>,
    /// What the customer said they paid, when given.
    pub expected: Option<Money>,
    /// The code was read from a pasted customer's message.
    pub from_message: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    Confirmed,
    NotSeen,
    CodeUsed,
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeCheckOutcome {
    pub result: CheckResult,
    pub message: String,
    pub receipt_id: Option<PaymentReceiptId>,
    pub payment_id: Option<CustomerPaymentId>,
    pub payment_code: Option<String>,
    pub amount: Option<Money>,
    /// What the customer said they paid, when it differs from what arrived.
    pub expected: Option<Money>,
    /// The branch that received it, when it is not the seller's.
    pub received_at_branch: Option<String>,
    /// Who used the code before, and when.
    pub used_by: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub used_at: Option<OffsetDateTime>,
    /// Wrong codes the seller has left today before they are stopped.
    pub tries_left: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoppedSeller {
    pub user_id: UserId,
    pub user_name: String,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub wrong_codes: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub last_try_at: OffsetDateTime,
}

/// How a payment came to count as confirmed (4.1), or why it is waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confirmation {
    Cash,
    Receipt,
    Statement,
    ChequeCleared,
    HandChecked,
    /// Not a payment: a credit note or other credit that counts once posted.
    Credit,
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreditLine {
    /// The credit's open item on Receivables: what a balance hold names.
    pub line_id: FinanceLineId,
    pub payment_id: Option<CustomerPaymentId>,
    pub document: String,
    pub date: Date,
    /// `mpesa`, `bank_transfer`, `cash` or `cheque`; blank for a credit that is not a payment.
    pub method: Option<String>,
    pub branch_id: Option<BranchId>,
    pub branch_name: Option<String>,
    pub recorded_by: Option<UserId>,
    /// What is left of it on account.
    pub open: Money,
    /// Of `open`, what is set aside: for orders by live balance holds (F3), or for a refund
    /// asked for and not yet sent (F6).
    pub held: Money,
    /// Of `held`, the part for refunds.
    #[serde(default)]
    pub refunding: Money,
    pub confirmation: Confirmation,
    pub checked_by_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomerMoney {
    pub customer_id: CustomerId,
    pub available: Money,
    /// Set aside for named orders (F3) or refunds asked for (F6).
    pub held: Money,
    pub waiting: Money,
    pub credits: Vec<CreditLine>,
}

#[derive(Debug, Clone)]
pub struct HandCheck {
    pub payment: CustomerPaymentId,
    pub note: String,
}

pub trait PaymentCheckerStore: Send + Sync {
    fn list_devices(
        &self,
        org: OrganizationId,
        branch: Option<BranchId>,
    ) -> impl Future<Output = AppResult<Vec<CheckerDevice>>> + Send;

    fn get_device(
        &self,
        org: OrganizationId,
        id: PaymentCheckerDeviceId,
    ) -> impl Future<Output = AppResult<Option<CheckerDevice>>> + Send;

    fn propose_device(
        &self,
        meta: &CommandMeta,
        device: &NewDevice,
    ) -> impl Future<Output = AppResult<CheckerDevice>> + Send;

    /// Approves a proposed phone, keeping the hash of its pairing code until `expires`.
    fn approve_device(
        &self,
        meta: &CommandMeta,
        id: PaymentCheckerDeviceId,
        expected_version: i32,
        code: &str,
        code_hash: &str,
        expires: OffsetDateTime,
    ) -> impl Future<Output = AppResult<DeviceApproval>> + Send;

    fn cancel_device(
        &self,
        meta: &CommandMeta,
        id: PaymentCheckerDeviceId,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<CheckerDevice>> + Send;

    /// Trades a pairing code for the phone's token: `None` when no approved phone has that
    /// code unexpired.
    fn pair_device(
        &self,
        code_hash: &str,
        token_hash: &str,
        app_version: Option<&str>,
    ) -> impl Future<Output = AppResult<Option<DeviceSession>>> + Send;

    /// The paired phone with this token, marking it seen.
    fn device_by_token(
        &self,
        token_hash: &str,
        app_version: Option<&str>,
    ) -> impl Future<Output = AppResult<Option<DeviceSession>>> + Send;

    fn device_config(
        &self,
        session: &DeviceSession,
    ) -> impl Future<Output = AppResult<DeviceConfig>> + Send;

    fn list_senders(
        &self,
        org: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<Sender>>> + Send;

    fn write_sender(
        &self,
        meta: &CommandMeta,
        sender: &str,
        active: bool,
    ) -> impl Future<Output = AppResult<Vec<Sender>>> + Send;

    fn list_patterns(
        &self,
        org: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<MessagePattern>>> + Send;

    /// Creates (`id` new) or replaces a pattern.
    fn write_pattern(
        &self,
        meta: &CommandMeta,
        id: PaymentMessagePatternId,
        expected_version: Option<i32>,
        values: &PatternValues,
    ) -> impl Future<Output = AppResult<MessagePattern>> + Send;

    /// Records what a phone read, in one transaction. A message id or M-Pesa code already
    /// held makes nothing new.
    fn record_messages(
        &self,
        session: &DeviceSession,
        receipts: &[NewReceipt],
        unread: &[NewUnread],
    ) -> impl Future<Output = AppResult<Vec<MessageResult>>> + Send;

    fn list_receipts(
        &self,
        org: OrganizationId,
        branch: Option<BranchId>,
        status: Option<ReceiptStatus>,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<Receipt>>> + Send;

    fn receipt_by_code(
        &self,
        org: OrganizationId,
        code: &str,
    ) -> impl Future<Output = AppResult<Option<Receipt>>> + Send;

    fn list_unread(
        &self,
        org: OrganizationId,
        open_only: bool,
    ) -> impl Future<Output = AppResult<Vec<UnreadMessage>>> + Send;

    fn resolve_unread(
        &self,
        meta: &CommandMeta,
        id: UnreadPaymentMessageId,
        note: &str,
    ) -> impl Future<Output = AppResult<UnreadMessage>> + Send;

    /// Wrong codes `user` tried today since their last confirmed code or cleared stop.
    fn wrong_codes(
        &self,
        org: OrganizationId,
        user: UserId,
    ) -> impl Future<Output = AppResult<i64>> + Send;

    /// Records the check and, when a receipt was found waiting, the customer payment from it,
    /// in one transaction with the command's idempotency.
    fn check_code(
        &self,
        meta: &CommandMeta,
        check: &CodeCheck,
    ) -> impl Future<Output = AppResult<CodeCheckOutcome>> + Send;

    fn stopped_sellers(
        &self,
        org: OrganizationId,
        branches: Option<Vec<BranchId>>,
    ) -> impl Future<Output = AppResult<Vec<StoppedSeller>>> + Send;

    fn clear_stop(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        user: UserId,
    ) -> impl Future<Output = AppResult<()>> + Send;

    fn customer_money(
        &self,
        org: OrganizationId,
        customer: CustomerId,
    ) -> impl Future<Output = AppResult<CustomerMoney>> + Send;

    /// Marks a payment checked by hand (4.5); the database refuses the person who recorded it.
    fn check_by_hand(
        &self,
        meta: &CommandMeta,
        check: &HandCheck,
    ) -> impl Future<Output = AppResult<CustomerMoney>> + Send;
}
