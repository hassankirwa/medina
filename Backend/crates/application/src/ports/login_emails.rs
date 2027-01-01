//! Invitation and password-reset emails: the identity provider emails the person a link to
//! choose their own password. Medina never sees, sets or sends a password.

use std::future::Future;

use medina_domain::shared::ids::{LoginEmailId, UserId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::CommandMeta;
use crate::error::AppResult;
use crate::ports::store::Member;

/// Why the link is sent. It follows from the person: not signed in yet, or has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginEmailPurpose {
    /// Creates the login if there is none; opening the link also proves the email is theirs.
    Invitation,
    PasswordReset,
}

impl LoginEmailPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Invitation => "invitation",
            Self::PasswordReset => "password_reset",
        }
    }
}

impl std::str::FromStr for LoginEmailPurpose {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "invitation" => Ok(Self::Invitation),
            "password_reset" => Ok(Self::PasswordReset),
            other => Err(format!("unknown login email purpose '{other}'")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginEmailStatus {
    /// Waiting for the worker, or being retried.
    Pending,
    /// The identity provider handed it to its mail server.
    Sent,
    Failed,
}

impl std::str::FromStr for LoginEmailStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending" => Ok(Self::Pending),
            "sent" => Ok(Self::Sent),
            "failed" => Ok(Self::Failed),
            other => Err(format!("unknown login email status '{other}'")),
        }
    }
}

/// The newest email asked for a member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginEmail {
    pub id: LoginEmailId,
    pub purpose: LoginEmailPurpose,
    pub status: LoginEmailStatus,
    /// Why it failed, safe to show.
    pub error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
}

/// Who a pending email is for, read when it is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginEmailRecipient {
    pub email: String,
    pub display_name: String,
    /// The identity provider's own ID, once the person has signed in.
    pub subject: Option<String>,
    pub purpose: LoginEmailPurpose,
    /// Still has access: an email queued before a suspension is not sent.
    pub has_access: bool,
}

pub trait LoginEmailStore: Send + Sync {
    /// Whether this installation sends them.
    fn login_emails_enabled(&self) -> bool;

    /// Records the email and queues it, in one transaction. Refused while one is on its way.
    fn request_login_email(
        &self,
        meta: &CommandMeta,
        user: UserId,
    ) -> impl Future<Output = AppResult<Member>> + Send;

    /// The recipient, or `None` when the email already ended.
    fn pending_login_email(
        &self,
        id: LoginEmailId,
    ) -> impl Future<Output = AppResult<Option<LoginEmailRecipient>>> + Send;

    /// Records how a pending email ended (`Err` with the reason), with its audit event.
    fn finish_login_email(
        &self,
        id: LoginEmailId,
        outcome: Result<(), &str>,
    ) -> impl Future<Output = AppResult<()>> + Send;
}

/// Why a link could not be sent. The text is safe to show and never carries credentials.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoginLinkError {
    /// Worth another try: the provider or its mail server did not answer.
    #[error("{0}")]
    Unavailable(String),
    /// Trying again changes nothing until someone acts.
    #[error("{0}")]
    Refused(String),
}

/// The identity provider, as far as logins for Medina's people go.
pub trait LoginProvider: Send + Sync {
    /// Makes sure the person has a login, then emails them a link to choose a password.
    fn send_link(
        &self,
        to: &LoginEmailRecipient,
    ) -> impl Future<Output = Result<(), LoginLinkError>> + Send;
}
