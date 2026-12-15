//! Application errors. The API maps each variant to a status and a stable code.
//! Messages are safe to show to callers: never SQL, tokens or connection strings.

use medina_domain::catalogue::CatalogueError;
use medina_domain::identity::AccessDenied;
use medina_domain::organization::StructureError;
use medina_domain::settings::SettingsError;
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
    /// A field breaks a rule with its own stable code (`QUANTITY_PRECISION`, `INVALID_UOM`),
    /// so a client can tell it from a malformed value.
    #[error("{message}")]
    InvalidValue {
        code: &'static str,
        field: String,
        message: String,
    },
    /// Unique business key already used (code, email, membership).
    #[error("{message}")]
    Duplicate { code: &'static str, message: String },
    #[error("the record was changed by someone else; reload and retry")]
    VersionConflict,
    #[error("Idempotency-Key was already used with a different request")]
    IdempotencyConflict,
    #[error("{0}")]
    InvalidState(String),
    /// Four-eyes review: a maker of the record tried to approve it or clear a duplicate flag
    /// on it (ADR 0009 §2, §5).
    #[error(
        "someone who drafted, edited or submitted a record cannot approve it or clear its duplicate flags"
    )]
    SelfApproval,
    /// A business precondition is not met; `code` is stable (e.g. `INCOMPLETE_RECORD`).
    #[error("{message}")]
    Precondition { code: &'static str, message: String },
    /// A warning the caller must confirm before going on, with what it is about in
    /// `details` (`POSSIBLE_DUPLICATE` with the candidates).
    #[error("{message}")]
    NeedsConfirmation {
        code: &'static str,
        message: String,
        details: serde_json::Value,
    },
    /// Another system (the mail server) refused or failed; `message` says why and is safe
    /// to show.
    #[error("{message}")]
    Upstream { code: &'static str, message: String },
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

impl From<CatalogueError> for AppError {
    fn from(error: CatalogueError) -> Self {
        match error {
            CatalogueError::SelfApproval => AppError::SelfApproval,
            CatalogueError::InvalidTransition { .. } | CatalogueError::Locked { .. } => {
                AppError::InvalidState(error.to_string())
            }
            // Only reachable through a bug in a caller; never shown as a user mistake.
            CatalogueError::MakersUnknown => AppError::internal(error),
            CatalogueError::InvalidText { field, .. }
            | CatalogueError::UnknownValue { field, .. }
            | CatalogueError::Invalid { field, .. } => AppError::field(field, error.to_string()),
            CatalogueError::Amount(amount) => amount.into(),
        }
    }
}

impl From<SettingsError> for AppError {
    fn from(error: SettingsError) -> Self {
        AppError::field(error.field, error.message)
    }
}

impl From<Vec<SettingsError>> for AppError {
    fn from(errors: Vec<SettingsError>) -> Self {
        AppError::Validation(
            errors
                .into_iter()
                .map(|e| FieldError {
                    field: e.field,
                    message: e.message,
                })
                .collect(),
        )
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

    #[test]
    fn catalogue_errors_keep_their_meaning() {
        use medina_domain::catalogue::lifecycle::{CatalogueStatus, ReviewAction};

        assert_eq!(
            AppError::from(CatalogueError::SelfApproval),
            AppError::SelfApproval
        );
        let moved = CatalogueError::InvalidTransition {
            status: CatalogueStatus::Approved,
            action: ReviewAction::Submit,
        };
        assert_eq!(
            AppError::from(moved),
            AppError::InvalidState("cannot submit a record that is approved".into())
        );
        assert!(matches!(
            AppError::from(CatalogueError::MakersUnknown),
            AppError::Internal(_)
        ));
        match AppError::from(CatalogueError::Invalid {
            field: "comment",
            message: "a reason is required",
        }) {
            AppError::Validation(fields) => assert_eq!(fields[0].field, "comment"),
            other => panic!("expected a validation error, got {other:?}"),
        }
    }
}
