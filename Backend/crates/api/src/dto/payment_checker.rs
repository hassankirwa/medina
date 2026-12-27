//! The payment checker and confirmed money (plan `finance-revision` F2). Money is decimal
//! text; times are RFC 3339.

use medina_application::ports::payment_checker::{
    AccountKind, CheckResult, CheckerDevice, CodeCheckOutcome, Confirmation, CreditLine,
    CustomerMoney, DeviceApproval, DeviceConfig, DeviceStatus, MessageOutcome, MessagePattern,
    MessageResult, Receipt, ReceiptStatus, Sender, StoppedSeller, UnreadMessage,
};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, Time};
use utoipa::ToSchema;
use uuid::Uuid;

fn hhmm(t: Time) -> String {
    format!("{:02}:{:02}", t.hour(), t.minute())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaymentAccountKindDto {
    MpesaTill,
    GulfBank,
}

impl From<AccountKind> for PaymentAccountKindDto {
    fn from(k: AccountKind) -> Self {
        match k {
            AccountKind::MpesaTill => Self::MpesaTill,
            AccountKind::GulfBank => Self::GulfBank,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckerDeviceStatusDto {
    Proposed,
    Approved,
    Paired,
    Cancelled,
}

/// A payment checker phone.
#[derive(Debug, Serialize, ToSchema)]
pub struct CheckerDeviceDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub label: String,
    pub status: CheckerDeviceStatusDto,
    /// The branch's opening hours, for the silent-phone warning.
    #[schema(example = "07:00")]
    pub opens_at: String,
    #[schema(example = "20:00")]
    pub closes_at: String,
    pub proposed_by_id: Uuid,
    pub proposed_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub proposed_at: OffsetDateTime,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    /// Until when the pairing code works.
    #[serde(with = "time::serde::rfc3339::option")]
    pub pairing_expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub paired_at: Option<OffsetDateTime>,
    pub app_version: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_seen_at: Option<OffsetDateTime>,
    /// Paired, inside opening hours, and not heard from for ten minutes.
    pub silent: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    /// Send it back as `expected_version`.
    pub version: i32,
}

impl From<CheckerDevice> for CheckerDeviceDto {
    fn from(d: CheckerDevice) -> Self {
        Self {
            id: d.id.as_uuid(),
            branch_id: d.branch_id.as_uuid(),
            branch_name: d.branch_name,
            label: d.label,
            status: match d.status {
                DeviceStatus::Proposed => CheckerDeviceStatusDto::Proposed,
                DeviceStatus::Approved => CheckerDeviceStatusDto::Approved,
                DeviceStatus::Paired => CheckerDeviceStatusDto::Paired,
                DeviceStatus::Cancelled => CheckerDeviceStatusDto::Cancelled,
            },
            opens_at: hhmm(d.opens_at),
            closes_at: hhmm(d.closes_at),
            proposed_by_id: d.proposed_by.as_uuid(),
            proposed_by_name: d.proposed_by_name,
            proposed_at: d.proposed_at,
            approved_by_name: d.approved_by_name,
            approved_at: d.approved_at,
            pairing_expires_at: d.pairing_expires_at,
            paired_at: d.paired_at,
            app_version: d.app_version,
            last_seen_at: d.last_seen_at,
            silent: d.silent,
            cancelled_at: d.cancelled_at,
            cancel_reason: d.cancel_reason,
            version: d.version,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ProposeDeviceRequest {
    pub branch_id: Option<Uuid>,
    pub label: Option<String>,
    /// HH:MM; blank: 07:00.
    pub opens_at: Option<String>,
    /// HH:MM; blank: 20:00.
    pub closes_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ApproveDeviceRequest {
    pub expected_version: i32,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CancelDeviceRequest {
    pub expected_version: i32,
    pub reason: Option<String>,
}

/// The approved phone and its pairing code, shown this once.
#[derive(Debug, Serialize, ToSchema)]
pub struct DeviceApprovalDto {
    pub device: CheckerDeviceDto,
    /// Type it on the phone within a day.
    #[schema(example = "40715283")]
    pub pairing_code: String,
}

impl From<DeviceApproval> for DeviceApprovalDto {
    fn from(a: DeviceApproval) -> Self {
        Self {
            device: a.device.into(),
            pairing_code: a.pairing_code,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SenderDto {
    #[schema(example = "MPESA")]
    pub sender: String,
    pub active: bool,
}

impl From<Sender> for SenderDto {
    fn from(s: Sender) -> Self {
        Self {
            sender: s.sender,
            active: s.active,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SenderRequest {
    pub sender: String,
    pub active: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MessagePatternDto {
    pub id: Uuid,
    pub name: String,
    pub sender: String,
    pub account_kind: PaymentAccountKindDto,
    /// A regular expression with named groups: amount (required), code, account, date, time,
    /// payer.
    pub pattern: String,
    /// `dmy`, `mdy` or `ymd`.
    pub date_order: String,
    pub active: bool,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl From<MessagePattern> for MessagePatternDto {
    fn from(p: MessagePattern) -> Self {
        Self {
            id: p.id.as_uuid(),
            name: p.name,
            sender: p.sender,
            account_kind: p.account_kind.into(),
            pattern: p.pattern,
            date_order: p.date_order,
            active: p.active,
            version: p.version,
            updated_at: p.updated_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MessagePatternRequest {
    pub name: Option<String>,
    pub sender: Option<String>,
    /// `mpesa_till` or `gulf_bank`.
    pub account_kind: Option<String>,
    pub pattern: Option<String>,
    /// `dmy` (default), `mdy` or `ymd`.
    pub date_order: Option<String>,
    pub active: bool,
    /// A real message the pattern must read; never written from guesses.
    pub sample: Option<String>,
    /// Required to change a pattern.
    pub expected_version: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct UnreadMessageDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub device_label: String,
    pub sender: String,
    /// With any balance removed.
    pub text: String,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
    pub resolved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub resolved_at: Option<OffsetDateTime>,
    pub resolve_note: Option<String>,
}

impl From<UnreadMessage> for UnreadMessageDto {
    fn from(m: UnreadMessage) -> Self {
        Self {
            id: m.id.as_uuid(),
            branch_id: m.branch_id.as_uuid(),
            branch_name: m.branch_name,
            device_label: m.device_label,
            sender: m.sender,
            text: m.text,
            received_at: m.received_at,
            resolved_by_name: m.resolved_by_name,
            resolved_at: m.resolved_at,
            resolve_note: m.resolve_note,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ResolveUnreadRequest {
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaymentReceiptStatusDto {
    Waiting,
    Confirmed,
}

impl From<PaymentReceiptStatusDto> for ReceiptStatus {
    fn from(s: PaymentReceiptStatusDto) -> Self {
        match s {
            PaymentReceiptStatusDto::Waiting => Self::Waiting,
            PaymentReceiptStatusDto::Confirmed => Self::Confirmed,
        }
    }
}

/// Money Medina's own account received.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaymentReceiptDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub account_kind: PaymentAccountKindDto,
    pub account_ref: Option<String>,
    /// `phone`, `daraja`, `bank` or `statement`.
    pub source: String,
    /// Shown to finance only: a seller who saw it could confirm anything.
    pub code: Option<String>,
    #[schema(example = "2040.00")]
    pub amount: String,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
    pub payer_name: Option<String>,
    pub status: PaymentReceiptStatusDto,
    pub customer_id: Option<Uuid>,
    pub customer_name: Option<String>,
    pub payment_id: Option<Uuid>,
    pub payment_code: Option<String>,
    pub confirmed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub confirmed_at: Option<OffsetDateTime>,
}

impl From<Receipt> for PaymentReceiptDto {
    fn from(r: Receipt) -> Self {
        Self {
            id: r.id.as_uuid(),
            branch_id: r.branch_id.as_uuid(),
            branch_name: r.branch_name,
            account_kind: r.account_kind.into(),
            account_ref: r.account_ref,
            source: r.source,
            code: r.code,
            amount: r.amount.to_string(),
            received_at: r.received_at,
            payer_name: r.payer_name,
            status: match r.status {
                ReceiptStatus::Waiting => PaymentReceiptStatusDto::Waiting,
                ReceiptStatus::Confirmed => PaymentReceiptStatusDto::Confirmed,
            },
            customer_id: r.customer_id.map(|c| c.as_uuid()),
            customer_name: r.customer_name,
            payment_id: r.payment_id.map(|p| p.as_uuid()),
            payment_code: r.payment_code,
            confirmed_by_name: r.confirmed_by_name,
            confirmed_at: r.confirmed_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CheckCodeRequest {
    /// The seller's branch.
    pub branch_id: Option<Uuid>,
    pub customer_id: Option<Uuid>,
    /// The code the customer reads out, or their whole message pasted.
    #[schema(example = "QA00TEST01")]
    pub code: Option<String>,
    /// What the customer says they paid.
    pub expected_amount: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CodeCheckResultDto {
    Confirmed,
    NotSeen,
    CodeUsed,
    Unreadable,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CodeCheckDto {
    pub result: CodeCheckResultDto,
    /// What to tell the seller.
    pub message: String,
    pub receipt_id: Option<Uuid>,
    pub payment_id: Option<Uuid>,
    pub payment_code: Option<String>,
    /// What arrived.
    pub amount: Option<String>,
    /// What the customer said, when it differs.
    pub expected: Option<String>,
    /// The branch that received it, when it is not the seller's.
    pub received_at_branch: Option<String>,
    pub used_by: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub used_at: Option<OffsetDateTime>,
    /// Wrong codes left today.
    pub tries_left: i64,
}

impl From<CodeCheckOutcome> for CodeCheckDto {
    fn from(o: CodeCheckOutcome) -> Self {
        Self {
            result: match o.result {
                CheckResult::Confirmed => CodeCheckResultDto::Confirmed,
                CheckResult::NotSeen => CodeCheckResultDto::NotSeen,
                CheckResult::CodeUsed => CodeCheckResultDto::CodeUsed,
                CheckResult::Unreadable => CodeCheckResultDto::Unreadable,
            },
            message: o.message,
            receipt_id: o.receipt_id.map(|r| r.as_uuid()),
            payment_id: o.payment_id.map(|p| p.as_uuid()),
            payment_code: o.payment_code,
            amount: o.amount.map(|a| a.to_string()),
            expected: o.expected.map(|a| a.to_string()),
            received_at_branch: o.received_at_branch,
            used_by: o.used_by,
            used_at: o.used_at,
            tries_left: o.tries_left,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StoppedSellerDto {
    pub user_id: Uuid,
    pub user_name: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub wrong_codes: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub last_try_at: OffsetDateTime,
}

impl From<StoppedSeller> for StoppedSellerDto {
    fn from(s: StoppedSeller) -> Self {
        Self {
            user_id: s.user_id.as_uuid(),
            user_name: s.user_name,
            branch_id: s.branch_id.as_uuid(),
            branch_name: s.branch_name,
            wrong_codes: s.wrong_codes,
            last_try_at: s.last_try_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ClearStopRequest {
    pub branch_id: Uuid,
    pub user_id: Uuid,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmationDto {
    Cash,
    Receipt,
    Statement,
    ChequeCleared,
    HandChecked,
    Credit,
    Waiting,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerCreditDto {
    /// The credit's open item: what a balance hold names as its source.
    pub line_id: Uuid,
    pub payment_id: Option<Uuid>,
    pub document: String,
    #[schema(example = "2026-12-24")]
    pub date: String,
    /// `mpesa`, `bank_transfer`, `cash` or `cheque`; blank for other credits.
    pub method: Option<String>,
    /// Where the money arrived: the payment's branch, else its entry's.
    pub branch_id: Option<Uuid>,
    pub branch_name: Option<String>,
    pub recorded_by_id: Option<Uuid>,
    /// What is left of it on account.
    pub open: String,
    /// Of `open`, what is set aside for orders, or for a refund asked for.
    pub held: String,
    /// Of `held`, the part for refunds.
    pub refunding: String,
    pub confirmation: ConfirmationDto,
    pub checked_by_name: Option<String>,
}

impl From<CreditLine> for CustomerCreditDto {
    fn from(c: CreditLine) -> Self {
        Self {
            line_id: c.line_id.as_uuid(),
            payment_id: c.payment_id.map(|p| p.as_uuid()),
            document: c.document,
            date: c.date.to_string(),
            method: c.method,
            branch_id: c.branch_id.map(|b| b.as_uuid()),
            branch_name: c.branch_name,
            recorded_by_id: c.recorded_by.map(|u| u.as_uuid()),
            open: c.open.to_string(),
            held: c.held.to_string(),
            refunding: c.refunding.to_string(),
            confirmation: match c.confirmation {
                Confirmation::Cash => ConfirmationDto::Cash,
                Confirmation::Receipt => ConfirmationDto::Receipt,
                Confirmation::Statement => ConfirmationDto::Statement,
                Confirmation::ChequeCleared => ConfirmationDto::ChequeCleared,
                Confirmation::HandChecked => ConfirmationDto::HandChecked,
                Confirmation::Credit => ConfirmationDto::Credit,
                Confirmation::Waiting => ConfirmationDto::Waiting,
            },
            checked_by_name: c.checked_by_name,
        }
    }
}

/// A customer's money on account (plan 4.1): available, held and waiting.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerMoneyDto {
    pub customer_id: Uuid,
    /// Confirmed and not held.
    pub available: String,
    /// Set aside for named orders or refunds.
    pub held: String,
    /// Recorded, not yet confirmed.
    pub waiting: String,
    pub credits: Vec<CustomerCreditDto>,
}

impl From<CustomerMoney> for CustomerMoneyDto {
    fn from(m: CustomerMoney) -> Self {
        Self {
            customer_id: m.customer_id.as_uuid(),
            available: m.available.to_string(),
            held: m.held.to_string(),
            waiting: m.waiting.to_string(),
            credits: m.credits.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct HandCheckRequest {
    /// Where you saw the money in Medina's own account.
    pub note: Option<String>,
}

// The phone's side.

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PairPhoneRequest {
    #[schema(example = "40715283")]
    pub pairing_code: String,
    pub app_version: Option<String>,
}

/// What the phone reads: its branch, approved senders and patterns.
#[derive(Debug, Serialize, ToSchema)]
pub struct PhoneConfigDto {
    pub device_id: Uuid,
    pub branch_id: Uuid,
    pub branch_name: String,
    /// Only these senders' messages are sent; every other is ignored on the phone.
    pub senders: Vec<String>,
    pub patterns: Vec<MessagePatternDto>,
}

impl From<DeviceConfig> for PhoneConfigDto {
    fn from(c: DeviceConfig) -> Self {
        Self {
            device_id: c.device_id.as_uuid(),
            branch_id: c.branch_id.as_uuid(),
            branch_name: c.branch_name,
            senders: c.senders,
            patterns: c.patterns.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PairedPhoneDto {
    /// Send as `Authorization: Device <token>`. Shown this once.
    pub token: String,
    pub config: PhoneConfigDto,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PhoneMessageDto {
    /// The phone's own id for the message: the same id twice makes one record.
    pub client_message_id: String,
    #[schema(example = "MPESA")]
    pub sender: String,
    /// The message, balance removed on the phone (removed again here).
    pub text: String,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PhoneMessagesRequest {
    pub messages: Vec<PhoneMessageDto>,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PhoneMessageOutcomeDto {
    Recorded,
    NotUnderstood,
    AlreadyHad,
    Refused,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PhoneMessageResultDto {
    pub client_message_id: String,
    pub outcome: PhoneMessageOutcomeDto,
}

impl From<MessageResult> for PhoneMessageResultDto {
    fn from(r: MessageResult) -> Self {
        Self {
            client_message_id: r.client_message_id,
            outcome: match r.outcome {
                MessageOutcome::Recorded => PhoneMessageOutcomeDto::Recorded,
                MessageOutcome::NotUnderstood => PhoneMessageOutcomeDto::NotUnderstood,
                MessageOutcome::AlreadyHad => PhoneMessageOutcomeDto::AlreadyHad,
                MessageOutcome::Refused => PhoneMessageOutcomeDto::Refused,
            },
        }
    }
}
