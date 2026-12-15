//! SMTP mailer (plan purchase-order-documents C.1), with `lettre` over Tokio and rustls (the
//! ring provider the rest of the workspace installs). Development points it at Mailpit.

use std::sync::Arc;

use lettre::message::header::ContentType;
use lettre::message::{Attachment as MailAttachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use medina_application::ports::mail::{
    DisabledMailer, MailError, Mailer, OutgoingEmail, SEND_TIMEOUT, SendFuture, SentEmail,
};
use uuid::Uuid;

use crate::config::{MailConfig, SmtpConfig, SmtpTls};

#[derive(Debug, thiserror::Error)]
pub enum MailSetupError {
    #[error("MAIL_FROM is not a valid sender: {0}")]
    From(String),
    #[error("cannot set up TLS for SMTP_HOST: {0}")]
    Tls(String),
}

/// Sends through one SMTP server; a connection per email (volume is small).
#[derive(Clone)]
pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
    /// The domain of the sender, for Message-IDs.
    domain: String,
}

impl std::fmt::Debug for SmtpMailer {
    // The transport holds the credentials: print the sender only.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpMailer")
            .field("from", &self.from.to_string())
            .finish_non_exhaustive()
    }
}

impl SmtpMailer {
    pub fn new(cfg: &SmtpConfig) -> Result<Self, MailSetupError> {
        let from: Mailbox = cfg
            .from
            .parse()
            .map_err(|e: lettre::address::AddressError| MailSetupError::From(e.to_string()))?;
        // lettre is built without its own provider: use the one the workspace installs.
        let _ = rustls::crypto::ring::default_provider().install_default();
        type Smtp = AsyncSmtpTransport<Tokio1Executor>;
        let builder = match cfg.tls {
            SmtpTls::None => Smtp::builder_dangerous(&cfg.host),
            SmtpTls::StartTls => {
                Smtp::starttls_relay(&cfg.host).map_err(|e| MailSetupError::Tls(e.to_string()))?
            }
            SmtpTls::Tls => {
                Smtp::relay(&cfg.host).map_err(|e| MailSetupError::Tls(e.to_string()))?
            }
        };
        let mut builder = builder.port(cfg.port).timeout(Some(SEND_TIMEOUT));
        if let (Some(user), Some(password)) = (&cfg.username, &cfg.password) {
            builder = builder.credentials(Credentials::new(user.clone(), password.clone()));
        }
        Ok(Self {
            transport: builder.build(),
            domain: from.email.domain().to_owned(),
            from,
        })
    }

    fn message(&self, email: &OutgoingEmail) -> Result<(Message, String), MailError> {
        let invalid = |e: &dyn std::fmt::Display| MailError::Invalid(e.to_string());
        let message_id = format!("<{}@{}>", Uuid::now_v7(), self.domain);
        let mut builder = Message::builder()
            .from(self.from.clone())
            .subject(email.subject.clone())
            .message_id(Some(message_id.clone()));
        for to in &email.to {
            builder = builder.to(to.parse::<Mailbox>().map_err(|e| invalid(&e))?);
        }
        for cc in &email.cc {
            builder = builder.cc(cc.parse::<Mailbox>().map_err(|e| invalid(&e))?);
        }
        let mut parts = MultiPart::mixed().singlepart(SinglePart::plain(email.body_text.clone()));
        for a in &email.attachments {
            let kind = ContentType::parse(&a.content_type).map_err(|e| invalid(&e))?;
            parts = parts
                .singlepart(MailAttachment::new(a.filename.clone()).body(a.bytes.clone(), kind));
        }
        let message = builder.multipart(parts).map_err(|e| invalid(&e))?;
        Ok((message, message_id))
    }
}

impl Mailer for SmtpMailer {
    fn sender(&self) -> Option<String> {
        Some(self.from.to_string())
    }

    fn send<'a>(&'a self, email: &'a OutgoingEmail) -> SendFuture<'a> {
        Box::pin(async move {
            let (message, message_id) = self.message(email)?;
            match self.transport.send(message).await {
                Ok(_) => Ok(SentEmail { message_id }),
                Err(e) => {
                    tracing::warn!(error = %e, "SMTP send failed");
                    Err(MailError::Failed(e.to_string()))
                }
            }
        })
    }
}

/// The mailer the configuration asks for: SMTP, or disabled when `SMTP_HOST` is unset.
pub fn mailer(cfg: &MailConfig) -> Result<Arc<dyn Mailer>, MailSetupError> {
    Ok(match &cfg.smtp {
        Some(smtp) => Arc::new(SmtpMailer::new(smtp)?),
        None => Arc::new(DisabledMailer),
    })
}
