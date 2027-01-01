//! Invitation and password-reset emails: who may ask for one, and the job that sends it.
//!
//! Inviting a person queues one in the same transaction, so an email that cannot be sent never
//! undoes an invitation or an import. Job kind `login_email`, payload `{login_email_id}`.

use std::sync::Arc;

use medina_domain::identity::Permission;
use medina_domain::shared::ids::{LoginEmailId, UserId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::jobs::{HandlerFuture, JobFailure, JobHandler};
use crate::ports::jobs::ClaimedJob;
use crate::ports::login_emails::{LoginEmailStore, LoginLinkError, LoginProvider};
use crate::ports::store::Member;

pub const LOGIN_EMAIL_JOB: &str = "login_email";
const NOT_SET_UP: &str = "Medina is not set up to send login emails yet";

#[derive(Debug, Serialize, Deserialize)]
pub struct LoginEmailPayload {
    pub login_email_id: Uuid,
}

/// Emails a member a link to choose a password: their invitation again if they have not signed
/// in yet, otherwise a password reset. It goes to the member's own address, so whoever asks
/// gains nothing by it. Requires `identity.user.manage`.
pub async fn request<S: LoginEmailStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    user: UserId,
) -> AppResult<Member> {
    principal.require(Permission::UserManage)?;
    if !store.login_emails_enabled() {
        return Err(AppError::Precondition {
            code: "LOGIN_EMAIL_NOT_SET_UP",
            message: NOT_SET_UP.into(),
        });
    }
    store
        .request_login_email(&principal.command(request_id, Some(idempotency)), user)
        .await
}

/// Sends queued login emails. Without a provider each one fails with a reason rather than
/// waiting for ever.
pub struct LoginEmailHandler<S, P> {
    store: S,
    provider: Option<P>,
}

impl<S, P> LoginEmailHandler<S, P> {
    pub fn new(store: S, provider: Option<P>) -> Arc<Self> {
        Arc::new(Self { store, provider })
    }
}

impl<S: LoginEmailStore, P: LoginProvider> LoginEmailHandler<S, P> {
    async fn work(&self, job: &ClaimedJob) -> Result<(), JobFailure> {
        let retry = |e: AppError| JobFailure::transient(e.to_string());
        let payload: LoginEmailPayload = serde_json::from_value(job.payload.clone())
            .map_err(|e| JobFailure::permanent(format!("payload: {e}")))?;
        let id = LoginEmailId::from_uuid(payload.login_email_id);
        let Some(to) = self.store.pending_login_email(id).await.map_err(retry)? else {
            return Ok(());
        };
        let sent = match &self.provider {
            _ if !to.has_access => Err(LoginLinkError::Refused(
                "their access was suspended before the email went out".into(),
            )),
            None => Err(LoginLinkError::Refused(NOT_SET_UP.into())),
            Some(provider) => provider.send_link(&to).await,
        };
        match sent {
            Ok(()) => self
                .store
                .finish_login_email(id, Ok(()))
                .await
                .map_err(retry),
            Err(LoginLinkError::Unavailable(why)) if job.attempts < job.max_attempts => {
                Err(JobFailure::transient(why))
            }
            Err(LoginLinkError::Unavailable(why) | LoginLinkError::Refused(why)) => {
                self.store
                    .finish_login_email(id, Err(&why))
                    .await
                    .map_err(retry)?;
                Err(JobFailure::permanent(why))
            }
        }
    }
}

impl<S, P> JobHandler for LoginEmailHandler<S, P>
where
    S: LoginEmailStore + 'static,
    P: LoginProvider + 'static,
{
    fn kind(&self) -> &'static str {
        LOGIN_EMAIL_JOB
    }

    fn handle<'a>(&'a self, job: &'a ClaimedJob) -> HandlerFuture<'a> {
        Box::pin(self.work(job))
    }
}
