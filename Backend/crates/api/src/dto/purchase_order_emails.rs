//! Emailing a purchase order with its PDF attached (plan purchase-order-documents C.1).

use medina_application::ports::names::Names;
use medina_application::ports::purchase_order_emails::{EmailStatus, PurchaseOrderEmail};
use medina_application::purchase_order_emails::{EmailDraft, EmailInput};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// A supplier contact with an email.
#[derive(Debug, Serialize, ToSchema)]
pub struct EmailSuggestionDto {
    pub name: String,
    pub role: Option<String>,
    pub email: String,
}

/// The file sent with the email: always the order's PDF.
#[derive(Debug, Serialize, ToSchema)]
pub struct EmailAttachmentDto {
    #[schema(example = "PO-00012.pdf")]
    pub filename: String,
    #[schema(example = "application/pdf")]
    pub content_type: String,
    pub size_bytes: u64,
}

/// The email Medina proposes for an order, to edit before sending.
#[derive(Debug, Serialize, ToSchema)]
pub struct OrderEmailDraftDto {
    pub order_id: Uuid,
    #[schema(example = "PO-00012")]
    pub number_label: String,
    /// The supplier contacts who take orders, else the first contact with an email.
    pub to: Vec<String>,
    pub cc: Vec<String>,
    #[schema(example = "Purchase order PO-00012 from Medina")]
    pub subject: String,
    /// Plain text, from the fixed template.
    pub body: String,
    /// Every supplier contact with an email.
    pub suggestions: Vec<EmailSuggestionDto>,
    pub attachment: EmailAttachmentDto,
    /// The sender emails go out as; `null` when email is not set up.
    #[schema(example = "Medina <no-reply@medina.test>")]
    pub from: Option<String>,
    /// Email is set up on this Medina; when `false`, sending is refused.
    pub enabled: bool,
}

impl From<EmailDraft> for OrderEmailDraftDto {
    fn from(d: EmailDraft) -> Self {
        Self {
            enabled: d.enabled(),
            order_id: d.order_id.as_uuid(),
            number_label: d.number,
            to: d.to,
            cc: d.cc,
            subject: d.subject,
            body: d.body,
            suggestions: d
                .suggestions
                .into_iter()
                .map(|s| EmailSuggestionDto {
                    name: s.name,
                    role: s.role,
                    email: s.email,
                })
                .collect(),
            attachment: EmailAttachmentDto {
                filename: d.attachment_filename,
                content_type: medina_application::purchase_order_emails::PDF_TYPE.into(),
                size_bytes: u64::try_from(d.attachment_bytes).unwrap_or(u64::MAX),
            },
            from: d.from,
        }
    }
}

/// The email to send. The order's PDF is attached by the server.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SendOrderEmailRequest {
    /// 1-10 addresses.
    #[schema(example = json!(["orders@supplier.example"]))]
    pub to: Vec<String>,
    /// 0-10 addresses, none also in `to`.
    #[serde(default)]
    pub cc: Vec<String>,
    /// 1-200 characters, one line.
    pub subject: String,
    /// Plain text, 1-5000 characters.
    pub body: String,
}

impl From<&SendOrderEmailRequest> for EmailInput {
    fn from(r: &SendOrderEmailRequest) -> Self {
        Self {
            to: r.to.clone(),
            cc: r.cc.clone(),
            subject: r.subject.clone(),
            body: r.body.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OrderEmailStatusDto {
    /// The mail server accepted it.
    Sent,
    /// It could not be sent; `error` says why.
    Failed,
}

impl From<EmailStatus> for OrderEmailStatusDto {
    fn from(s: EmailStatus) -> Self {
        match s {
            EmailStatus::Sent => Self::Sent,
            EmailStatus::Failed => Self::Failed,
        }
    }
}

/// One attempt to email the order.
#[derive(Debug, Serialize, ToSchema)]
pub struct OrderEmailDto {
    pub id: Uuid,
    pub purchase_order_id: Uuid,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    #[schema(example = "PO-00012.pdf")]
    pub attachment_filename: String,
    pub attachment_bytes: i32,
    pub status: OrderEmailStatusDto,
    /// Why it failed (the mail server's reason); `null` when sent.
    pub error: Option<String>,
    /// The `Message-ID` it went out with; `null` when it failed.
    pub message_id: Option<String>,
    pub sent_by: Uuid,
    pub sent_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub sent_at: OffsetDateTime,
}

impl OrderEmailDto {
    pub fn named(e: PurchaseOrderEmail, names: &Names) -> Self {
        Self {
            id: e.id.as_uuid(),
            purchase_order_id: e.purchase_order_id.as_uuid(),
            sent_by_name: names.user(e.sent_by),
            sent_by: e.sent_by.as_uuid(),
            to: e.to,
            cc: e.cc,
            subject: e.subject,
            body: e.body,
            attachment_filename: e.attachment_filename,
            attachment_bytes: e.attachment_bytes,
            status: e.status.into(),
            error: e.error,
            message_id: e.message_id,
            sent_at: e.sent_at,
        }
    }
}

/// An order's emails, newest first.
#[derive(Debug, Serialize, ToSchema)]
pub struct OrderEmailList {
    pub items: Vec<OrderEmailDto>,
}
