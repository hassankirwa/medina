//! Emails sent with a purchase order attached (plan purchase-order-documents C.1). Every
//! attempt is kept, sent or failed; the log is append-only.

use medina_domain::shared::ids::{OrganizationId, PurchaseOrderEmailId, PurchaseOrderId, UserId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// How an attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailStatus {
    /// The mail server accepted it.
    Sent,
    /// The mail server could not be reached, refused it or timed out.
    Failed,
}

impl EmailStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            EmailStatus::Sent => "sent",
            EmailStatus::Failed => "failed",
        }
    }
}

impl std::str::FromStr for EmailStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "sent" => Ok(EmailStatus::Sent),
            "failed" => Ok(EmailStatus::Failed),
            other => Err(format!("unknown email status '{other}'")),
        }
    }
}

/// One email with an order attached, as recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOrderEmail {
    pub id: PurchaseOrderEmailId,
    pub purchase_order_id: PurchaseOrderId,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub attachment_filename: String,
    pub attachment_bytes: i32,
    pub status: EmailStatus,
    /// Why it failed; `None` when sent.
    pub error: Option<String>,
    /// The `Message-ID` it went out with; `None` when it failed.
    pub message_id: Option<String>,
    pub sent_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub sent_at: OffsetDateTime,
}

/// An attempt to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOrderEmail {
    pub purchase_order_id: PurchaseOrderId,
    /// "PO-00012", for the audit trail.
    pub number: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub attachment_filename: String,
    pub attachment_bytes: i32,
    pub status: EmailStatus,
    pub error: Option<String>,
    pub message_id: Option<String>,
}

pub trait PurchaseOrderEmailStore: Send + Sync {
    /// The email a completed send recorded under this request's idempotency key, if any (same
    /// actor and request, else a conflict). Read before sending, so a retried request does not
    /// send twice.
    fn replayed_email(
        &self,
        meta: &CommandMeta,
    ) -> impl Future<Output = AppResult<Option<PurchaseOrderEmail>>> + Send;

    /// Records the attempt with its audit event, and completes the idempotency key when the
    /// meta carries one.
    fn record_email(
        &self,
        meta: &CommandMeta,
        email: &NewOrderEmail,
    ) -> impl Future<Output = AppResult<PurchaseOrderEmail>> + Send;

    /// The order's emails, newest first.
    fn list_emails(
        &self,
        organization: OrganizationId,
        order: PurchaseOrderId,
    ) -> impl Future<Output = AppResult<Vec<PurchaseOrderEmail>>> + Send;
}
