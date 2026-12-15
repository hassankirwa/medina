//! Outgoing email (plan purchase-order-documents C.1). Medina sends a purchase order to the
//! supplier itself, with the PDF attached; the adapter speaks SMTP. The port is object-safe so
//! the API holds whichever mailer the configuration chose (SMTP, disabled, or a test capture).

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

/// How long a send may take. Under the API's 30 s request timeout, so a slow mail server is
/// recorded as a failure rather than the request being cut off.
pub const SEND_TIMEOUT: Duration = Duration::from_secs(25);

/// A file sent with the email.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub filename: String,
    /// MIME type, e.g. `application/pdf`.
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// One email, already checked by the use case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingEmail {
    /// `Medina <no-reply@medina.test>`.
    pub from: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    /// Plain text.
    pub body_text: String,
    pub attachments: Vec<Attachment>,
}

/// What the mail server accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentEmail {
    /// The `Message-ID` header the email went out with.
    pub message_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MailError {
    /// No mail server is configured (`SMTP_HOST` unset).
    #[error("email is not set up")]
    Disabled,
    /// The message could not be built from the addresses or text given.
    #[error("{0}")]
    Invalid(String),
    /// The mail server could not be reached, refused the message or timed out. The text is
    /// the server's reason, safe to show: it never carries credentials.
    #[error("{0}")]
    Failed(String),
}

pub type SendFuture<'a> = Pin<Box<dyn Future<Output = Result<SentEmail, MailError>> + Send + 'a>>;

pub trait Mailer: Send + Sync {
    /// The sender emails go out as, or `None` when email is not set up.
    fn sender(&self) -> Option<String>;

    /// Hands the email to the mail server; resolves once the server accepted or refused it.
    fn send<'a>(&'a self, email: &'a OutgoingEmail) -> SendFuture<'a>;
}

/// The mailer when no mail server is configured: never sends.
#[derive(Debug, Clone, Copy, Default)]
pub struct DisabledMailer;

impl Mailer for DisabledMailer {
    fn sender(&self) -> Option<String> {
        None
    }

    fn send<'a>(&'a self, _: &'a OutgoingEmail) -> SendFuture<'a> {
        Box::pin(async { Err(MailError::Disabled) })
    }
}
