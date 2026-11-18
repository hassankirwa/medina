//! Application errors. The API maps each variant to a status and a stable code.
//! Messages are safe to show to callers: never SQL, tokens or connection strings.

use medina_domain::identity::AccessDenied;
use medina_domain::organization::StructureError;
use medina_domain::shared::amount::AmountError;
use serde::{Deserialize, Serialize};

/// A validation problem with one input field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldError {
    pub field: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AppError {
    /// No usable credentials: missing, invalid, expired or revoked token.
    #[error("authentication required: {0}")]
    Unauthenticated(String),
    /// Valid identity-provider account with no Medina user or membership.
    #[error("account is not provisioned for Medina")]
    NotProvisioned,
    #[error("account is disabled")]
    AccountDisabled,
    #[error("access denied: {0}")]
    Forbidden(String),
    /// Missing, or hidden because it belongs to another organization or an unauthorized scope.
    #[error("{0} not found")]
    NotFound(&'static str),
    #[error("validation failed")]
    Validation(Vec<FieldError>),
    /// Unique business key already used (code, email, membership).
    #[error("{message}")]
    Duplicate { code: &'static str, message: String },
    #[error("the record was changed by someone else; reload and retry")]
    VersionConflict,
    #[error("Idempotency-Key was already used with a different request")]
    IdempotencyConflict,
    #[error("{0}")]
    InvalidState(String),
    /// Unexpected failure. The detail is logged, never returned to callers.
    #[error("internal error")]
    Internal(String),
}

impl AppError {
    pub fn field(field: impl Into<String>, message: impl Into<String>) -> Self {
        AppError::Validation(vec![FieldError {
            field: field.into(),
            message: message.into(),
        }])
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        AppError::Internal(error.to_string())
    }
}

impl From<AccessDenied> for AppError {
    fn from(denied: AccessDenied) -> Self {
        AppError::Forbidden(denied.to_string())
    }
}

impl From<StructureError> for AppError {
    fn from(error: StructureError) -> Self {
        let field = match &error {
            StructureError::InvalidCode { field, .. }
            | StructureError::InvalidName { field }
            | StructureError::UnknownValue { field, .. } => *field,
        };
        AppError::field(field, error.to_string())
    }
}

impl From<AmountError> for AppError {
    fn from(error: AmountError) -> Self {
        AppError::field(error.field(), error.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;
    use medina_domain::shared::amount::PositiveAmount;

    #[test]
    fn amount_errors_become_field_errors() {
        let err: AppError = PositiveAmount::parse("strength", "0")
            .expect_err("zero is refused")
            .into();
        match err {
            AppError::Validation(fields) => {
                assert_eq!(fields.len(), 1);
                assert_eq!(fields[0].field, "strength");
                assert_eq!(fields[0].message, "strength must be greater than zero");
            }
            other => panic!("expected a validation error, got {other:?}"),
        }
    }
}
