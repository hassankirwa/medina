//! Identity-provider boundary (Keycloak via OIDC, ADR 0004).

use time::OffsetDateTime;

/// Claims from an access token whose signature, issuer, audience and lifetime were verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedToken {
    pub issuer: String,
    pub subject: String,
    /// Identity-provider session (`sid`). Used for sign-out revocation.
    pub session_id: Option<String>,
    pub issued_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    pub email: Option<String>,
    pub email_verified: bool,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    /// Bad signature, wrong issuer/audience, expired, malformed, unsupported algorithm…
    /// The reason is for logs only.
    #[error("invalid token: {0}")]
    Invalid(String),
    /// Signing keys could not be loaded from the identity provider.
    #[error("identity provider keys unavailable: {0}")]
    KeysUnavailable(String),
}

/// Verifies bearer access tokens. Implementations fail closed.
pub trait TokenVerifier: Send + Sync {
    fn verify(&self, token: &str)
    -> impl Future<Output = Result<VerifiedToken, TokenError>> + Send;
}
